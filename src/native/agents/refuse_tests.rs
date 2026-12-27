//! `bob agents refuse` over fixture vaults: add, replace, clear, and
//! byte-identical replay of the one `⚠️ AGENT:` row; `intent_digest`
//! stability; Gmail route rows left alone; inert reason and fix text; and
//! the typed refusals.

use std::{ffi::OsStr, fs, path::PathBuf};

use super::waits::WaitRule;
use super::{
    refuse::{plan_refuse, Refusal, RefuseAction, RefuseInput, RefusePlan},
    refuse_cli::install,
    requests::{request_for_task, scan_requests, Request},
    store::{AgentsError, AgentsVault},
};
use crate::native::{
    env::TestEnvGuard, gmail::sync::health, note_tasks, task_warning_row,
};

const WORK: &str = "\
---
type: \"[[area]]\"
---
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

    fn plan(&self, input: &RefuseInput) -> Result<RefusePlan, AgentsError> {
        let root = self.root();
        let settings = note_tasks::read_settings(&root);
        let vault = AgentsVault::with_folder(root, "agents".to_owned());
        plan_refuse(&vault, &settings, input)
    }

    fn refuse(&self, input: &RefuseInput) -> RefusePlan {
        let plan = self.plan(input).expect("plan refuse");
        install(&plan).expect("install refuse");
        plan
    }
}

fn set(locator: &str, reason: &str, fix: &str) -> RefuseInput {
    RefuseInput {
        locator: locator.to_owned(),
        refusal: Some(Refusal {
            reason: reason.to_owned(),
            fix: fix.to_owned(),
        }),
    }
}

fn clear(locator: &str) -> RefuseInput {
    RefuseInput {
        locator: locator.to_owned(),
        refusal: None,
    }
}

#[test]
fn add_replace_clear_and_replay_touch_only_the_one_row() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    let before = vault.scan()[0].clone();
    let locator = before.locator.clone();

    let added = vault.refuse(&set(
        &locator,
        "not open for dispatch",
        "add Garden to dispatch_ok, or remove the tag",
    ));
    let with_row = WORK.replace(
        "#agent\n",
        "#agent\n  - ⚠️ AGENT: not open for dispatch · add Garden to \
         dispatch_ok, or remove the tag\n",
    );
    assert_eq!(vault.read("work.md"), with_row);
    let report = &added.report;
    assert!(report.changed);
    assert_eq!(report.action, RefuseAction::Added);
    assert_eq!(report.locator, locator);
    assert_eq!((report.residence.as_str(), report.line), ("work.md", 4));
    assert_eq!(
        report.row.as_deref(),
        Some(
            "⚠️ AGENT: not open for dispatch · add Garden to dispatch_ok, \
             or remove the tag"
        )
    );

    // The id-less locator still names the task: refuse never touches the
    // task line. A replay is byte-identical.
    let replay = vault.refuse(&set(
        &locator,
        "not open for dispatch",
        "add Garden to dispatch_ok, or remove the tag",
    ));
    assert!(!replay.report.changed);
    assert_eq!(replay.report.action, RefuseAction::Unchanged);
    assert_eq!(vault.read("work.md"), with_row);

    let replaced = vault.refuse(&set(
        &locator,
        "daily cap of 12 reached",
        "runs after midnight",
    ));
    assert_eq!(replaced.report.action, RefuseAction::Replaced);
    assert_eq!(
        vault.read("work.md"),
        WORK.replace(
            "#agent\n",
            "#agent\n  - ⚠️ AGENT: daily cap of 12 reached · runs after midnight\n",
        )
    );

    let cleared = vault.refuse(&clear(&locator));
    assert_eq!(cleared.report.action, RefuseAction::Cleared);
    assert_eq!(cleared.report.row, None);
    assert_eq!(vault.read("work.md"), WORK);
    let again = vault.refuse(&clear(&locator));
    assert_eq!(again.report.action, RefuseAction::Unchanged);
    assert!(!again.report.changed);
    assert_eq!(vault.read("work.md"), WORK);
}

#[test]
fn refusal_text_inside_a_sase_recipe_is_never_a_managed_row() {
    let vault = Fixture::new();
    let source = "- [ ] #task Recipe #agent ^recipe\n\
                  \t```sase\n\
                  \t- ⚠️ AGENT: fake refusal · fake fix\n\
                  \t```\n";
    vault.write("work.md", source);
    let request = vault.one("work:recipe");
    assert_eq!(request.sase_block.state, "present");

    let clear_noop = vault.refuse(&clear("work:recipe"));
    assert_eq!(clear_noop.report.action, RefuseAction::Unchanged);
    assert!(!clear_noop.report.changed);
    assert_eq!(vault.read("work.md"), source);

    vault.refuse(&set("work:recipe", "real refusal", "check config"));
    let added = vault.read("work.md");
    assert!(added.contains("⚠️ AGENT: fake refusal · fake fix"));
    assert!(added.contains("⚠️ AGENT: real refusal · check config"));
    assert_eq!(added.matches("⚠️ AGENT:").count(), 2);

    vault.refuse(&clear("work:recipe"));
    let after_clear = vault.read("work.md");
    assert!(after_clear.contains("⚠️ AGENT: fake refusal · fake fix"));
    assert!(!after_clear.contains("⚠️ AGENT: real refusal · check config"));
}

#[test]
fn intent_digest_is_stable_across_add_replace_and_clear() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    let base = vault.scan()[0].clone();
    let mut digests = vec![base.digest.clone()];
    for input in [
        set(&base.locator, "not open for dispatch", "add Garden"),
        set(
            &base.locator,
            "8 returns await review",
            "review one to resume",
        ),
        clear(&base.locator),
    ] {
        let plan = vault.refuse(&input);
        let now = vault.scan()[0].clone();
        assert_eq!(now.intent_digest, base.intent_digest, "{input:?}");
        assert_eq!(plan.report.intent_digest, base.intent_digest);
        assert_eq!(plan.report.digest, now.digest);
        assert_eq!(plan.report.note_revision, now.note_revision);
        assert_eq!(now.occurrence, base.occurrence);
        assert_eq!(now.locator, base.locator);
        digests.push(now.digest);
    }
    // The block digest sees every row edit; clearing restores it.
    assert_ne!(digests[1], digests[0]);
    assert_ne!(digests[2], digests[1]);
    assert_eq!(digests[3], digests[0]);
}

#[test]
fn gmail_route_rows_and_agent_rows_never_touch_each_other() {
    let vault = Fixture::new();
    let gmail_row = "\t- ⚠️ **GMAIL ROUTE:** `#/missing` unknown note — \
                     create the note or change the label";
    let note = format!(
        "- [ ] #task [[mail/a|✉️ A]] #agent ^mail-a\n{gmail_row}\n- [ ] #task B\n"
    );
    vault.write("inbox.md", &note);

    vault.refuse(&set("inbox:mail-a", "mail tasks stay manual", "use #bob"));
    let refused = vault.read("inbox.md");
    assert_eq!(
        refused,
        format!(
            "- [ ] #task [[mail/a|✉️ A]] #agent ^mail-a\n\t- ⚠️ AGENT: mail \
             tasks stay manual · use \\#bob\n{gmail_row}\n- [ ] #task B\n"
        )
    );
    assert_eq!(
        health::existing_warning(&refused, 1).as_deref(),
        Some(gmail_row)
    );

    // Gmail's clear deletes only its own row, and refuse's clear only its own.
    let gmail_cleared =
        health::apply_warning_edit(&refused, 1, None).expect("gmail clear");
    assert!(
        gmail_cleared.contains("⚠️ AGENT: mail tasks"),
        "{gmail_cleared}"
    );
    assert!(!gmail_cleared.contains("GMAIL ROUTE"), "{gmail_cleared}");
    vault.refuse(&clear("inbox:mail-a"));
    assert_eq!(vault.read("inbox.md"), note);
}

#[test]
fn gmail_route_rows_render_byte_identically_through_the_shared_helper() {
    let row = "\t- ⚠️ **GMAIL ROUTE:** `#/job` ok";
    let note = "## Tasks\n- [ ] #task [[mail/a|✉️ A]]\n- [ ] #task other\n";
    let marker = "⚠️ **GMAIL ROUTE:**";
    let gmail = health::apply_warning_edit(note, 2, Some(row)).expect("add");
    let shared =
        task_warning_row::apply_warning_edit(note, 2, marker, Some(row))
            .expect("add");
    assert_eq!(gmail, shared);
    assert_eq!(
        gmail,
        "## Tasks\n- [ ] #task [[mail/a|✉️ A]]\n\t- ⚠️ **GMAIL ROUTE:** \
         `#/job` ok\n- [ ] #task other\n"
    );
}

#[test]
fn reason_and_fix_text_is_inert() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    let locator = vault.scan()[0].locator.clone();
    let plan = vault.refuse(&set(
        &locator,
        "see [[secret note]] #urgent [due:: 2026-12-20]\n- [ ] #task forged",
        "run <% tp.file.title %> then ^evil",
    ));
    let row = plan.report.row.expect("row");
    assert_eq!(
        row,
        "⚠️ AGENT: see \\[\\[secret note\\]\\] \\#urgent \\[due\\:\\: \
         2026-12-20\\] - \\[ \\] \\#task forged · run &lt;\\% tp.file.title \
         %> then \\^evil"
    );
    let contents = vault.read("work.md");
    let written = contents
        .lines()
        .find(|line| line.contains("⚠️ AGENT:"))
        .expect("row line");
    assert_eq!(written, format!("  - {row}"));
    for hazard in ["[[", "<%", "::", " #", " ^evil"] {
        assert!(!written.contains(hazard), "{hazard} in {written}");
    }
    // Still one task line per authored task; the forged task never appears.
    let settings = note_tasks::read_settings(&vault.root());
    assert_eq!(note_tasks::scan(&contents, &settings).tasks().len(), 2);
    assert_eq!(vault.scan().len(), 1);
}

#[test]
fn exactly_one_row_remains_and_nested_rows_belong_to_their_child() {
    let vault = Fixture::new();
    let note = "\
- [ ] #task Parent #agent ^parent
\t- ⚠️ AGENT: old · fix one
\t- a note
\t- ⚠️ AGENT: duplicate · fix two
\t- [ ] #task Child #agent ^child
\t\t- ⚠️ AGENT: child refused · child fix
";
    vault.write("work.md", note);
    let parent_intent = vault.one("work:parent").intent_digest;
    let child_intent = vault.one("work:child").intent_digest;

    vault.refuse(&set("work:parent", "new", "fix"));
    let parent_set = "\
- [ ] #task Parent #agent ^parent
\t- ⚠️ AGENT: new · fix
\t- a note
\t- [ ] #task Child #agent ^child
\t\t- ⚠️ AGENT: child refused · child fix
";
    assert_eq!(vault.read("work.md"), parent_set);
    assert_eq!(vault.one("work:parent").intent_digest, parent_intent);

    vault.refuse(&clear("work:parent"));
    let parent_clear = parent_set.replace("\t- ⚠️ AGENT: new · fix\n", "");
    assert_eq!(vault.read("work.md"), parent_clear);
    assert_eq!(vault.one("work:parent").intent_digest, parent_intent);

    // The child's row is the child's, and its intent never moves either.
    vault.refuse(&clear("work:child"));
    assert_eq!(
        vault.read("work.md"),
        parent_clear.replace("\t\t- ⚠️ AGENT: child refused · child fix\n", "")
    );
    assert_eq!(vault.one("work:child").intent_digest, child_intent);
    assert_eq!(vault.one("work:parent").intent_digest, parent_intent);
}

#[test]
fn a_new_row_takes_the_task_s_child_indentation() {
    let vault = Fixture::new();
    // No children and no indented lines: one tab under the task's indent.
    vault.write("bare.md", "- [ ] #task A ^a\n\t- [ ] #task B ^b\n");
    vault.refuse(&set("bare:b", "why", "fix"));
    assert_eq!(
        vault.read("bare.md"),
        "- [ ] #task A ^a\n\t- [ ] #task B ^b\n\t\t- ⚠️ AGENT: why · fix\n"
    );
    // Existing children set the indentation, and CRLF is kept.
    vault.write("crlf.md", "- [ ] #task A ^a\r\n    - note\r\n");
    vault.refuse(&set("crlf:a", "why", "fix"));
    assert_eq!(
        vault.read("crlf.md"),
        "- [ ] #task A ^a\r\n    - ⚠️ AGENT: why · fix\r\n    - note\r\n"
    );
}

#[test]
fn closed_tasks_empty_text_and_missing_tasks_refuse_without_writing() {
    let vault = Fixture::new();
    let note = "- [x] #task Done #agent ^done\n- [-] #task Gone ^gone\n- [ ] #task Live ^live\n";
    vault.write("work.md", note);
    for locator in ["work:done", "work:gone"] {
        for input in [set(locator, "why", "fix"), clear(locator)] {
            let error = vault.plan(&input).expect_err("closed");
            assert_eq!((error.code, error.exit_code), ("task_closed", 2));
        }
    }
    for (reason, fix, flag) in
        [(" ", "fix", "--reason"), ("why", "\n\t", "--fix")]
    {
        let error = vault
            .plan(&set("work:live", reason, fix))
            .expect_err("empty");
        assert_eq!((error.code, error.exit_code), ("invalid_value", 2));
        assert!(error.message.contains(flag), "{}", error.message);
    }
    let error = vault
        .plan(&set("work:nope", "why", "fix"))
        .expect_err("gone");
    assert_eq!(error.code, "task_not_found");
    assert_eq!(vault.read("work.md"), note);
}

#[test]
fn install_refuses_a_note_that_changed_after_planning() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    let locator = vault.scan()[0].locator.clone();
    let plan = vault.plan(&set(&locator, "why", "fix")).expect("plan");
    vault.write("work.md", &WORK.replace("Other", "Other!"));
    let error = install(&plan).expect_err("stale");
    assert_eq!((error.code, error.exit_code), ("stale_note", 1));
    assert_eq!(vault.read("work.md"), WORK.replace("Other", "Other!"));
}

#[test]
fn refuse_preserves_task_sase_blocks_when_setting_and_clearing_row() {
    let vault = Fixture::new();
    let initial = concat!(
        "---\ntype: \"[[area]]\"\n---\n",
        "- [ ] #task Deploy #agent ^dep\n",
        "  ```sase\n",
        "  - ⚠️ AGENT: decoy inside fence\n",
        "echo unindented body\n",
        "  ```\n",
    );
    vault.write("work.md", initial);
    vault.refuse(&set("work:dep", "not open", "add to dispatch_ok"));
    let after_set = vault.read("work.md");
    assert_eq!(
        after_set,
        concat!(
            "---\ntype: \"[[area]]\"\n---\n",
            "- [ ] #task Deploy #agent ^dep\n",
            "  - ⚠️ AGENT: not open · add to dispatch_ok\n",
            "  ```sase\n",
            "  - ⚠️ AGENT: decoy inside fence\n",
            "echo unindented body\n",
            "  ```\n",
        )
    );
    vault.refuse(&clear("work:dep"));
    assert_eq!(vault.read("work.md"), initial);
}

const ROW: &str = "⚠️ AGENT: the task is blocked (dep) · unblock it";

/// The block digest and the intent digest of `^mirror`.
fn digests(vault: &Fixture) -> (String, String) {
    let request = vault.one("work:mirror");
    (request.digest, request.intent_digest)
}

/// `bob task tidy` used to file the row as a note, once per run.
#[test]
fn filed_copies_go_and_one_direct_row_stays() {
    let vault = Fixture::new();
    let head = "- [?] #task Mirror #agent ^mirror\n";
    let body = "\t- [ ] A requirement\n\t- **Notes**\n\t\t- Mine\n";
    let after = "\t\t- Also mine\n- [ ] #task Other ^other\n";
    let direct = format!("\t- {ROW}\n");
    let filed = format!("\t\t- {ROW}\n");
    let clean = format!("{head}{body}{after}");
    let healed = format!("{head}{direct}{body}{after}");
    vault.write("work.md", &clean);
    let (_, intent) = digests(&vault);
    let row = || set("work:mirror", "the task is blocked (dep)", "unblock it");
    for (contents, action) in [
        // With the direct row, and with nothing but copies.
        (
            format!("{head}{direct}{body}{filed}{filed}{after}"),
            RefuseAction::Replaced,
        ),
        (
            format!("{head}{body}{filed}{after}"),
            RefuseAction::Replaced,
        ),
        // Tidy had a copy of another refusal to file, too.
        (
            format!("{head}{direct}{body}\t\t- ⚠️ AGENT: busy · wait\n{after}"),
            RefuseAction::Replaced,
        ),
    ] {
        vault.write("work.md", &contents);
        let (dirty, now) = digests(&vault);
        assert_eq!(now, intent, "{contents}");
        let plan = vault.refuse(&row());
        assert_eq!(plan.report.action, action);
        assert_eq!(vault.read("work.md"), healed);
        assert_eq!(plan.report.intent_digest, intent);
        assert_eq!(plan.report.digest, digests(&vault).0);
        assert_ne!(plan.report.digest, dirty);
        assert_eq!(digests(&vault).1, intent);
        let again = vault.refuse(&row());
        assert_eq!(again.report.action, RefuseAction::Unchanged);

        vault.write("work.md", &contents);
        let plan = vault.refuse(&clear("work:mirror"));
        assert_eq!(plan.report.action, RefuseAction::Cleared);
        assert_eq!(vault.read("work.md"), clean);
        assert_eq!(digests(&vault).1, intent);
    }
}

#[test]
fn a_copy_above_the_direct_row_never_takes_its_place() {
    let vault = Fixture::new();
    let note = |rows: [&str; 2]| {
        format!(
            "- [?] #task Mirror #agent ^mirror\r\n\t- [ ] First\r\n\t- \
             **Notes**\r\n{}\t- [ ] Second\r\n{}\t- [ ] Third\r\n",
            rows[0], rows[1]
        )
    };
    let copy = "\t\t- ⚠️ AGENT: old · fix\r\n";
    vault.write("work.md", &note([copy, "\t- ⚠️ AGENT: old · fix\r\n"]));
    let (_, intent) = digests(&vault);
    vault.refuse(&set("work:mirror", "new", "fix"));
    assert_eq!(
        vault.read("work.md"),
        note(["", "\t- ⚠️ AGENT: new · fix\r\n"])
    );
    assert_eq!(digests(&vault).1, intent);
}

#[test]
fn only_a_leaf_row_as_bob_writes_it_in_notes_is_a_copy() {
    let vault = Fixture::new();
    for kept in [
        // A detail, a continuation, or a fence beneath it.
        "\t- **Notes**\n\t\t- ⚠️ AGENT: busy · wait\n\t\t\t- why?\n",
        "\t- **Notes**\n\t\t- ⚠️ AGENT: busy · wait\n\t\t  still busy\n",
        "\t- **Notes**\n\t\t- ⚠️ AGENT: busy · wait\n\t\t  ```\n\t\t  x\n\t\t  ```\n",
        // Not both parts, or not quite the writer's form.
        "\t- **Notes**\n\t\t- ⚠️ AGENT: ask who owns this\n",
        "\t- **Notes**\n\t\t- ⚠️ AGENT: · wait\n",
        "\t- **Notes**\n\t\t- ⚠️ AGENT: busy · \n",
        "\t- **Notes**\n\t\t- [ ] ⚠️ AGENT: busy · wait\n",
        "\t- **Notes**\n\t\t- See ⚠️ AGENT: busy · wait\n",
        // Another row of Bob's, another drawer, or no drawer at all.
        "\t- **Notes**\n\t\t- ⚠️ **KEEP ROUTE:** busy · wait\n",
        "\t- **Future Work**\n\t\t- ⚠️ AGENT: busy · wait\n",
        "\t- Notes\n\t\t- ⚠️ AGENT: busy · wait\n",
        "\t- **Notes**\n\t\t- a note\n\t\t\t- ⚠️ AGENT: busy · wait\n",
        "\t- [ ] A requirement\n\t\t- ⚠️ AGENT: busy · wait\n",
        // Somebody's example.
        "\t- **Notes**\n\t\t```md\n\t\t- ⚠️ AGENT: busy · wait\n\t\t```\n",
        "\t- **Notes**\n\t\t> - ⚠️ AGENT: busy · wait\n",
    ] {
        let head = "- [?] #task Mirror #agent ^mirror\n";
        let note = format!("{head}{kept}");
        vault.write("work.md", &note);
        let (_, intent) = digests(&vault);
        let cleared = vault.refuse(&clear("work:mirror"));
        assert_eq!(cleared.report.action, RefuseAction::Unchanged, "{note}");
        vault.refuse(&set("work:mirror", "new", "fix"));
        assert_eq!(
            vault.read("work.md"),
            format!("{head}\t- ⚠️ AGENT: new · fix\n{kept}")
        );
        assert_eq!(digests(&vault).1, intent);
        // It is part of what the task asks for.
        vault.write("work.md", &note.replace("busy", "idle"));
        if kept.contains("busy") {
            assert_ne!(digests(&vault).1, intent, "{note}");
        }
    }
}

#[test]
fn a_nested_task_keeps_its_copies_and_neither_intent_moves() {
    let vault = Fixture::new();
    let note = |parent: &str, child: &str| {
        format!(
            "- [?] #task Mirror #agent ^mirror\n\t- [ ] First\n\
             \t- [?] #task Child #agent ^child\n\t\t- [ ] Second\n\
             \t\t- **nOtEs**\n\t\t\t- Hers\n{child}\
             \t- **NOTES**\n\t\t- His\n{parent}"
        )
    };
    let parent = "\t\t- ⚠️ AGENT: busy · wait\n";
    let child = "\t\t\t- ⚠️ AGENT: busy · wait\n";
    vault.write("work.md", &note(parent, child));
    let intents = || {
        ["work:mirror", "work:child"].map(|task| vault.one(task).intent_digest)
    };
    let before = intents();
    vault.refuse(&clear("work:child"));
    assert_eq!(vault.read("work.md"), note(parent, ""));
    assert_eq!(intents(), before);
    vault.write("work.md", &note(parent, child));
    vault.refuse(&clear("work:mirror"));
    assert_eq!(vault.read("work.md"), note("", child));
    assert_eq!(intents(), before);
}
