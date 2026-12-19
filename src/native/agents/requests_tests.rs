//! `bob agents requests` record tests over fixture vaults: lane selection,
//! block digests, flags, locators, Blocked reasons, the snapshot, the
//! parent chain, and the JSON schema.

use std::{ffi::OsStr, fs};

use serde_json::json;

use super::requests::{
    request_for_note_line, request_for_task, request_image_for_task,
    scan_requests, snapshot_title, Request, MAX_REQUEST_IMAGE_BYTES,
};
use crate::native::env::TestEnvGuard;

struct Fixture {
    dir: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(dir.path().join("vault")).expect("vault dir");
        let cache = dir.path().join("cache");
        let env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache.as_os_str())),
            ("BOB_NO_CACHE", None),
            ("BOB_NOW", Some(OsStr::new("2026-12-15 09:00"))),
            ("TZ", Some(OsStr::new("UTC"))),
        ]);
        Self { dir, _env: env }
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.dir.path().join("vault").join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, contents).expect("write note");
    }

    fn scan(&self) -> Vec<Request> {
        scan_requests(&self.dir.path().join("vault"), "agents")
            .expect("scan")
            .requests
    }

    fn one(&self, locator: &str) -> Request {
        request_for_task(&self.dir.path().join("vault"), "agents", locator)
            .expect("one task")
            .0
    }
}

fn find<'a>(requests: &'a [Request], title: &str) -> &'a Request {
    requests
        .iter()
        .find(|request| request.snapshot.title == title)
        .unwrap_or_else(|| panic!("no request titled {title:?}"))
}

fn titles(requests: &[Request]) -> Vec<&str> {
    requests
        .iter()
        .map(|request| request.snapshot.title.as_str())
        .collect()
}

#[test]
fn lanes_pick_live_tagged_tasks_and_list_blocked_as_ineligible() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Ready one #agent ^ready\n\
         - [*] #task Next one #agent ^next\n\
         - [/] #task Pending one #agent_plan ^wip\n\
         - [?] #task Blocked one #agent_research ^blocked\n\
         - [x] #task Done one #agent ^done\n\
         - [-] #task Cancelled one #agent ^gone\n\
         - [ ] #task Untagged one ^plain\n\
         - [ ] #task Near miss #agents #agenda ^near\n\
         - [ ] #task Code span `#agent` only ^code\n\
         - [ ] #task Child tag only ^child\n  \
           - mentions #agent in a note\n",
    );
    let requests = vault.scan();
    assert_eq!(
        titles(&requests),
        ["Ready one", "Next one", "Pending one", "Blocked one"]
    );
    let lanes: Vec<(&str, bool, Option<&str>)> = requests
        .iter()
        .map(|request| (request.lane, request.eligible, request.mode))
        .collect();
    assert_eq!(
        lanes,
        [
            ("ready", true, Some("agent")),
            ("next", true, Some("agent")),
            ("in_progress", true, Some("agent_plan")),
            ("blocked", false, Some("agent_research")),
        ]
    );
    assert!(requests[..3]
        .iter()
        .all(|request| request.blocked_reason.is_none()));
    assert!(requests[3].blocked_reason.is_some());

    let done = vault.one("work:done");
    assert_eq!((done.lane, done.eligible), ("done", false));
    let gone = vault.one("work:gone");
    assert_eq!((gone.lane, gone.eligible), ("cancelled", false));
    let plain = vault.one("work:plain");
    assert_eq!(
        (plain.lane, plain.mode, plain.eligible),
        ("ready", None, true)
    );
}

#[test]
fn hidden_excluded_and_archive_folders_are_not_scanned() {
    let vault = Fixture::new();
    vault.write("work.md", "- [ ] #task Live #agent ^live\n");
    vault.write("_templates/t.md", "- [ ] #task Template #agent\n");
    vault.write(".hidden/h.md", "- [ ] #task Hidden #agent\n");
    assert_eq!(titles(&vault.scan()), ["Live"]);
}

#[test]
fn digest_is_stable_outside_the_block_and_changes_inside_it() {
    let vault = Fixture::new();
    let note = |before: &str, child: &str, after: &str| {
        format!(
            "---\ntype: \"[[area]]\"\n---\n{before}\
             - [ ] #task Target #agent ^target\n  \
               - {child}\n  \
               - [ ] a req\n\
             {after}"
        )
    };
    vault.write(
        "work.md",
        &note("", "note one", "- [ ] #task Other ^other\n"),
    );
    let base = vault.one("work:target").digest;
    assert_eq!(base.len(), 12);
    assert!(base.bytes().all(|byte| byte.is_ascii_hexdigit()));

    // Unrelated edits elsewhere in the note keep the digest.
    vault.write(
        "work.md",
        &note(
            "# Heading\n\nIntro paragraph.\n",
            "note one",
            "- [x] #task Other, edited ^other\n- [ ] #task New\n",
        ),
    );
    assert_eq!(vault.one("work:target").digest, base);
    // Trailing whitespace and CRLF endings are not edits.
    vault.write(
        "work.md",
        &note("", "note one   ", "- [ ] #task Other ^other\n")
            .replace('\n', "\r\n"),
    );
    assert_eq!(vault.one("work:target").digest, base);

    // Any edit inside the block changes it.
    for edited in [
        note("", "note two", "- [ ] #task Other ^other\n"),
        note("", "note one", "- [ ] #task Other ^other\n")
            .replace("[ ] a req", "[-] a req"),
        note("", "note one", "- [ ] #task Other ^other\n")
            .replace("- [ ] #task Target", "- [/] #task Target"),
        note(
            "",
            "note one\n    - nested addition",
            "- [ ] #task Other ^other\n",
        ),
    ] {
        vault.write("work.md", &edited);
        assert_ne!(vault.one("work:target").digest, base, "{edited}");
    }
}

#[test]
fn sase_state_is_structured_and_fence_decoys_stay_out_of_request_facts() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Recipe #agent ^recipe\n\
         \t```sase\n\
         \t+demo %m:@xlarge #plan\n\
         \tCheck {{ bead_id }}\n\
         \t- [ ] #task Literal #agent ^trap\n\
         \t- ⚠️ AGENT: fake refusal · fake fix\n\
         \t![[mail/2026/fake|Thread]] ![secret](img/secret.png) [[agents/fake]]\n\
         \t```\n\
         \t- [ ] Real requirement\n\
         \t- Authored note\n",
    );

    let requests = vault.scan();
    assert_eq!(titles(&requests), ["Recipe"]);
    let request = &requests[0];
    assert_eq!(request.sase_block.state, "present");
    assert_eq!(request.sase_block.line, Some(2));
    assert_eq!(
        request.sase_block.text.as_deref(),
        Some(
            "+demo %m:@xlarge #plan\nCheck {{ bead_id }}\n\
             - [ ] #task Literal #agent ^trap\n\
             - ⚠️ AGENT: fake refusal · fake fix\n\
             ![[mail/2026/fake|Thread]] ![secret](img/secret.png) [[agents/fake]]"
        )
    );
    let revision = request.sase_block.revision.as_deref().unwrap();
    assert_eq!(
        revision,
        "sha256:7168d0354376821fedd99937b8123c1e1eb7a2b81133dd57457708941de7db4f"
    );
    assert!(request.sase_block.diagnostics.is_empty());
    assert_eq!(request.snapshot.reqs.len(), 1);
    assert_eq!(request.snapshot.reqs[0].text, "Real requirement");
    assert_eq!(
        request
            .snapshot
            .notes
            .iter()
            .map(|note| note.text.as_str())
            .collect::<Vec<_>>(),
        ["Authored note"]
    );
    assert!(request.snapshot.images.is_empty());
    assert_eq!(request.flags, Default::default());
    assert!(request.agent_links.is_empty());
}

#[test]
fn invalid_sase_candidates_are_reported_without_hiding_requests_or_siblings() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Duplicate #agent ^duplicate\n\
         \t```sase\n\
         \tfirst\n\
         \t```\n\
         \t```sase\n\
         \tsecond\n\
         \t```\n\
         - [ ] #task Unclosed #agent ^unclosed\n\
         \t```sase\n\
         \tstill literal\n\
         - [ ] #task Sibling #agent ^sibling\n",
    );

    let requests = vault.scan();
    assert_eq!(titles(&requests), ["Duplicate", "Unclosed", "Sibling"]);
    let duplicate = &requests[0].sase_block;
    assert_eq!(duplicate.state, "invalid");
    assert_eq!(duplicate.line, Some(2));
    assert_eq!(duplicate.text, None);
    assert_eq!(duplicate.revision, None);
    assert_eq!(duplicate.diagnostics.len(), 1);
    assert_eq!(duplicate.diagnostics[0].code, "duplicate_sase_block");
    assert_eq!(duplicate.diagnostics[0].line, 5);

    let unclosed = &requests[1].sase_block;
    assert_eq!(unclosed.state, "invalid");
    assert_eq!(unclosed.line, Some(9));
    assert_eq!(unclosed.diagnostics[0].code, "unclosed_sase_block");
    assert_eq!(requests[2].sase_block.state, "absent");
}

#[test]
fn uncertain_direct_sase_indentation_is_an_invalid_request_state() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Ambiguous #agent ^ambiguous\n\
         \t\t```sase\n\
         \t\trecipe\n\
         \t\t```\n",
    );
    let request = vault.one("work:ambiguous");
    assert_eq!(request.sase_block.state, "invalid");
    assert_eq!(request.sase_block.line, Some(2));
    assert_eq!(request.sase_block.diagnostics.len(), 1);
    assert_eq!(
        request.sase_block.diagnostics[0].code,
        "ambiguous_sase_block_indent"
    );
}

#[test]
fn both_request_digests_protect_exact_sase_source_bytes() {
    let vault = Fixture::new();
    let note = |payload: &str| {
        format!(
            "- [ ] #task Exact #agent ^exact\n\
             \t```sase\n\
             \t+demo\n\
             \t{payload}\n\
             \t```\n"
        )
    };
    vault.write("work.md", &note("Keep this"));
    let base = vault.one("work:exact");
    assert_eq!(base.sase_block.state, "present");

    for edited in [note("Keep this "), note("Keep\n\tthis"), note("Keep\tthis")]
    {
        vault.write("work.md", &edited);
        let current = vault.one("work:exact");
        assert_ne!(current.digest, base.digest, "{edited:?}");
        assert_ne!(current.intent_digest, base.intent_digest, "{edited:?}");
    }

    // The raw candidate bytes remain protected even when it is malformed.
    let invalid = "- [ ] #task Exact #agent ^exact\n\t```sase\n\tKeep this\n";
    vault.write("work.md", invalid);
    let invalid_base = vault.one("work:exact");
    assert_eq!(invalid_base.sase_block.state, "invalid");
    vault.write("work.md", &invalid.replace("Keep this", "Keep this "));
    let invalid_edit = vault.one("work:exact");
    assert_ne!(invalid_edit.digest, invalid_base.digest);
    assert_ne!(invalid_edit.intent_digest, invalid_base.intent_digest);
}

#[test]
fn refusal_digest_exclusion_applies_only_to_real_direct_rows() {
    let vault = Fixture::new();
    let note = |reason: &str| {
        format!(
            "- [ ] #task Fenced example #agent ^fenced\n\
             \t```text\n\
             \t- ⚠️ AGENT: {reason} · fake fix\n\
             \t```\n"
        )
    };
    vault.write("work.md", &note("first"));
    let first = vault.one("work:fenced");
    vault.write("work.md", &note("second"));
    let second = vault.one("work:fenced");
    assert_ne!(first.intent_digest, second.intent_digest);
}

#[test]
fn flags_report_gmail_recurring_and_prj_lines() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Line mail #agent [[mail/2026/thread-a|Thread]] ^line-mail\n\
         - [ ] #task Wire mail #agent ^wire-mail\n  \
           - [[mail/2026/thread-b]]\n\
         - [ ] #task Mention only #agent ^mention\n  \
           - see [[mail/2026/thread-c]] for context\n\
         - [ ] #task Daily chore #agent [repeat:: every day when done] ^chore\n\
         - [ ] #task Project done #agent #prj ^prj\n",
    );
    let requests = vault.scan();
    let flags = |title: &str| {
        let flags = find(&requests, title).flags;
        (flags.gmail, flags.recurring, flags.prj_line)
    };
    assert_eq!(
        flags("Line mail [[mail/2026/thread-a|Thread]]"),
        (true, false, false)
    );
    assert_eq!(flags("Wire mail"), (true, false, false));
    assert_eq!(flags("Mention only"), (false, false, false));
    assert_eq!(flags("Daily chore"), (false, true, false));
    assert_eq!(flags("Project done"), (false, false, true));
}

#[test]
fn locators_use_block_ids_or_the_idless_stable_key() {
    let vault = Fixture::new();
    vault.write(
        "projects/bob-cli.md",
        "- [ ] #task With id #agent ^with-id\n\
         - [ ] #task Same text #agent\n\
         - [ ] #task Same text #agent\n",
    );
    let requests = vault.scan();
    assert_eq!(requests[0].locator, "projects/bob-cli.md#^with-id");
    assert_eq!(requests[0].block_id.as_deref(), Some("with-id"));
    let first = &requests[1].locator;
    let second = &requests[2].locator;
    assert!(first.starts_with("projects/bob-cli.md@"), "{first}");
    assert_eq!(first.len(), "projects/bob-cli.md@".len() + 8);
    assert_eq!(second, &format!("{first}~2"));
    assert_eq!(requests[1].block_id, None);

    // Every locator form resolves the same task.
    for locator in [
        "bob-cli:with-id",
        "projects/bob-cli:^with-id",
        "[[bob-cli#^with-id]]",
        "[[projects/bob-cli#^with-id|alias]]",
        "projects/bob-cli.md#^with-id",
    ] {
        assert_eq!(
            vault.one(locator).locator,
            requests[0].locator,
            "{locator}"
        );
    }
    assert_eq!(vault.one(first).line, 2);
    assert_eq!(vault.one(second).line, 3);
}

#[test]
fn task_locator_refusals_are_typed() {
    let vault = Fixture::new();
    vault.write("work.md", "- [ ] #task A ^a\n- plain bullet ^b\n- [ ] #task C ^c\n- [ ] #task D ^c\n");
    vault.write("x/dup.md", "");
    vault.write("y/dup.md", "");
    let root = vault.dir.path().join("vault");
    let code = |locator: &str| {
        request_for_task(&root, "agents", locator)
            .expect_err(locator)
            .code
    };
    assert_eq!(code("not a locator"), "invalid_locator");
    assert_eq!(code("work:"), "invalid_locator");
    assert_eq!(code("missing:a"), "task_not_found");
    assert_eq!(code("work:zzz"), "task_not_found");
    assert_eq!(code("work:b"), "not_a_task");
    assert_eq!(code("work:c"), "ambiguous_task");
    assert_eq!(code("dup:a"), "ambiguous_note");
    assert_eq!(code("work.md@0123abcd"), "task_not_found");
    let missing = request_for_task(&root.join("nope"), "agents", "work:a")
        .expect_err("missing vault");
    assert_eq!(missing.code, "vault_missing");
}

#[test]
fn note_line_requests_match_locator_requests_for_anchored_and_plain_tasks() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Plain task\n- [ ] #task Anchored task ^anchored\n",
    );
    let root = vault.dir.path().join("vault");
    for line in [1, 2] {
        let from_line = request_for_note_line(&root, "agents", "work", line)
            .expect("note and line resolve")
            .0;
        let from_locator =
            request_for_task(&root, "agents", &from_line.locator)
                .expect("generated locator resolves")
                .0;
        assert_eq!(from_line, from_locator, "line {line}");
    }
}

#[test]
fn note_line_refusals_cover_invalid_excluded_and_missing_notes() {
    let vault = Fixture::new();
    vault.write("work.md", "- [ ] #task Live ^live\nparagraph\n");
    vault.write("_templates/template.md", "- [ ] #task Template ^template\n");
    let root = vault.dir.path().join("vault");
    let refused = |note: &str, line: usize| {
        request_for_note_line(&root, "agents", note, line).expect_err(note)
    };

    for bad in ["../outside.md", ".hidden/work.md"] {
        let error = refused(bad, 1);
        assert_eq!(error.code, "invalid_locator", "{bad}");
        assert_eq!(error.exit_code, 2, "{bad}");
    }
    for missing in ["_templates/template.md", "missing.md"] {
        let error = refused(missing, 1);
        assert_eq!(error.code, "task_not_found", "{missing}");
        assert_eq!(error.exit_code, 2, "{missing}");
    }
    for line in [0, 2, 3] {
        let error = refused("work.md", line);
        assert_eq!(error.code, "not_a_task", "line {line}");
        assert_eq!(error.exit_code, 2, "line {line}");
    }
}

#[test]
fn note_line_containment_works_when_the_vault_root_is_a_symlink() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let vault = Fixture::new();
        vault.write("work.md", "- [ ] #task Through alias ^task\n");
        let alias = vault.dir.path().join("vault-alias");
        symlink(vault.dir.path().join("vault"), &alias)
            .expect("symlink vault root");
        let found = request_for_note_line(&alias, "agents", "work", 1)
            .expect("symlinked vault root is contained")
            .0;
        assert_eq!(found.locator, "work.md#^task");
    }
}

#[cfg(unix)]
#[test]
fn note_line_rejects_an_external_symlink_before_reading_invalid_utf8() {
    use std::os::unix::fs::symlink;

    let vault = Fixture::new();
    let outside = vault.dir.path().join("outside.md");
    fs::write(&outside, [0xff, 0xfe]).expect("invalid UTF-8 fixture");
    symlink(&outside, vault.dir.path().join("vault/escape.md"))
        .expect("external note symlink");

    let error = request_for_note_line(
        &vault.dir.path().join("vault"),
        "agents",
        "escape.md",
        1,
    )
    .expect_err("external symlink must be refused before content read");
    assert_eq!(error.code, "invalid_locator");
    assert_eq!(error.exit_code, 2);
}

#[test]
fn fenced_requests_and_prerequisites_stay_inert() {
    let vault = Fixture::new();
    let root = vault.dir.path().join("vault");
    vault.write(
        "work.md",
        concat!(
            "~~~text\n- [ ] #task Pretend #agent ^trap\n~~~\n",
            "- [ ] #task Broken #agent ^broken\n",
            "  ```sase\n  - ```\n  - [ ] #task Trap #agent [id:: fake__id] ^next\n",
            "- [?] #task Next #agent_plan [dependsOn:: fake__id] ^next\n",
            "\t- ```SASE\n",
            "\t  - ```\n",
            "\t  - [ ] #task Trap #agent ^next\n",
            "\t  - [[mail/thread]]\n",
            "\t  - [ ] Fake req\n",
            "\t  - **Drawer**\n",
            "\t  - ![[fake.png]]\n",
            "\t  ```\n",
            "\t- [ ] Real req\n",
            "\t\t~~~text\n\t\t- [ ] Nested trap\n\t\t~~~\n",
            "\t- **Notes**\n\t\t- Real note\n",
        ),
    );

    let requests = vault.scan();
    assert_eq!(titles(&requests), ["Broken", "Next"]);
    let next = find(&requests, "Next");
    assert_eq!(next.mode, Some("agent_plan"));
    assert_eq!(next.blocked_reason, Some("unknown"));
    assert!(!next.flags.gmail);
    assert!(next.snapshot.images.is_empty());
    assert_eq!(next.snapshot.reqs.len(), 1);
    assert_eq!(next.snapshot.reqs[0].text, "Real req");
    assert_eq!(next.snapshot.notes.len(), 1);
    assert_eq!(next.snapshot.notes[0].text, "Real note");
    assert_eq!(vault.one("work:next"), *next);
    assert!(request_for_task(&root, "agents", "work:trap").is_err());
    let _uncached =
        TestEnvGuard::set(&[("BOB_NO_CACHE", Some(OsStr::new("1")))]);
    assert_eq!(vault.scan(), requests);
}

#[test]
fn blocked_reasons_follow_blocked_marks_precedence() {
    let vault = Fixture::new();
    vault.write(
        "deps.md",
        "- [ ] #task Open prereq [id:: deps__open] ^open\n\
         - [x] #task Closed prereq [id:: deps__closed] ^closed\n",
    );
    vault.write(
        "work.md",
        "- [?] #task Held by dep #agent [dependsOn:: deps__open] ^dep\n\
         - [?] #task Dep closed #agent [dependsOn:: deps__closed] ^stale\n\
         - [?] #task Dep unknown #agent [dependsOn:: nowhere__x] ^unknown\n\
         - [?] #task Project held #agent #prj_is_blocked ^prj-held\n\
         - [?] #task Awaiting #agent #awaiting_reply [scheduled:: 2026-12-20] ^awaiting\n\
         - [?] #task Recurring #agent [repeat:: every week] [scheduled:: 2026-12-20] ^repeat\n\
         - [?] #task Ladder #agent [priority:: medium] [scheduled:: 2026-12-20] ^ladder\n\
         - [?] #task By hand #agent [scheduled:: 2026-12-20] ^hand\n\
         - [?] #task Due today #agent [scheduled:: 2026-12-15] ^today\n",
    );
    let requests = vault.scan();
    let reasons: Vec<(&str, Option<&str>)> = requests
        .iter()
        .map(|request| {
            (
                request.block_id.as_deref().unwrap_or(""),
                request.blocked_reason,
            )
        })
        .collect();
    assert_eq!(
        reasons,
        [
            ("dep", Some("dep")),
            ("stale", Some("stale")),
            ("unknown", Some("unknown")),
            ("prj-held", Some("prj")),
            ("awaiting", Some("awaiting")),
            ("repeat", Some("repeat")),
            ("ladder", Some("priority")),
            ("hand", Some("date")),
            ("today", Some("stale")),
        ]
    );
    assert!(requests.iter().all(|request| !request.eligible));
    // --task reads the same prerequisite index.
    assert_eq!(vault.one("work:dep").blocked_reason, Some("dep"));
    assert_eq!(vault.one("work:stale").blocked_reason, Some("stale"));
}

#[test]
fn snapshot_holds_title_reqs_stamped_notes_and_images() {
    let vault = Fixture::new();
    fs::create_dir_all(vault.dir.path().join("vault/img")).expect("img dir");
    fs::write(vault.dir.path().join("vault/img/a.png"), b"png").expect("png");
    fs::write(vault.dir.path().join("vault/img/b.jpg"), b"jpg").expect("jpg");
    vault.write(
        "work.md",
        "- [/] #task Fix images from Google Keep! #agent #bob [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] (type:: dev) [created:: 2026-12-01] ^gkeep\n  \
           - The image should be rendered ![[img/a.png|400]]\n  \
           - *2026-12-14 18:33* — Stamped by Bryan ![[b.jpg]]\n  \
           - *2026-12-14 18:40 · 🤖 bob-cli-k3* — Signed by an agent\n    \
             - nested note ![remote](https://example.com/x.png) ![local](img/a.png)\n  \
           - [[mail/2026/thread]]\n  \
           - [ ] first req\n    \
             - [ ] nested req\n  \
           - [-] dropped req\n  \
           - 🛠️ **WORK LOG**\n    \
             - *2026-12-14 18:33* — 🤖 bob-cli-k3 picked up on athena\n  \
           - [ ] #task A subtask is not a note ^sub\n    \
             - subtask note\n",
    );
    let request = vault.one("work:gkeep");
    let snapshot = &request.snapshot;
    assert_eq!(snapshot.title, "Fix images from Google Keep!");
    let reqs: Vec<(usize, &str, usize, &str, &str)> = snapshot
        .reqs
        .iter()
        .map(|req| {
            (
                req.n,
                req.path.as_str(),
                req.depth,
                req.state,
                req.text.as_str(),
            )
        })
        .collect();
    assert_eq!(
        reqs,
        [
            (1, "1", 1, "pending", "first req"),
            (2, "1.1", 2, "pending", "nested req"),
            (3, "2", 1, "dropped", "dropped req"),
        ]
    );
    let notes: Vec<(Option<&str>, Option<&str>, usize, &str)> = snapshot
        .notes
        .iter()
        .map(|note| {
            (
                note.stamp.as_deref(),
                note.signer.as_deref(),
                note.depth,
                note.text.as_str(),
            )
        })
        .collect();
    assert_eq!(
        notes,
        [
            (None, None, 1, "The image should be rendered ![[img/a.png|400]]"),
            (Some("2026-12-14 18:33"), None, 1, "Stamped by Bryan ![[b.jpg]]"),
            (
                Some("2026-12-14 18:40"),
                Some("bob-cli-k3"),
                1,
                "Signed by an agent"
            ),
            (
                None,
                None,
                2,
                "nested note ![remote](https://example.com/x.png) ![local](img/a.png)"
            ),
        ]
    );
    assert_eq!(snapshot.images, ["img/a.png", "img/b.jpg"]);
    assert!(request.flags.gmail);
    assert_eq!(request.agent_links.len(), 1);
    assert_eq!(request.agent_links[0].target, "agents/2026/bob-cli-k3");
    assert_eq!(request.agent_links[0].stem, "bob-cli-k3");
    assert_eq!(
        request.agent_links[0].alias.as_deref(),
        Some("🤖 bob-cli-k3")
    );
}

#[test]
fn image_export_keeps_owned_note_and_embed_positions_and_is_bounded() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task ![[img/a.png|400]] #agent ^image\n",
            "  - A note ![inline](img/a.png \"400\")\n",
            "    - Nested note ![[img/a.png|wide]]\n",
            "  - [ ] Requirement ![[img/b.png|240]]\n",
            "- [ ] #task Sibling ![[img/c.png]] ^sibling\n",
        ),
    );
    for (path, bytes) in [
        ("img/a.png", b"first image".as_slice()),
        ("img/b.png", b"second image".as_slice()),
        ("img/c.png", b"sibling image".as_slice()),
    ] {
        let target = vault.dir.path().join("vault").join(path);
        fs::create_dir_all(target.parent().expect("image parent"))
            .expect("image directory");
        fs::write(target, bytes).expect("image bytes");
    }
    let request = vault.one("work:image");
    assert_eq!(request.snapshot.images, ["img/a.png", "img/b.png"]);

    let (_, _, image) = request_image_for_task(
        &vault.dir.path().join("vault"),
        "agents",
        "work:image",
        &request.digest,
        1,
    )
    .expect("first owned image");
    assert_eq!(image.index, 1);
    assert_eq!(image.note, "work.md");
    assert_eq!(image.size, b"first image".len() as u64);
    assert_eq!(image.base64, "Zmlyc3QgaW1hZ2U=");
    assert_eq!(
        image.positions,
        [
            super::requests::ImagePosition {
                owner_kind: "title",
                owner_position: 1,
                embed_position: 1,
                line: 1,
            },
            super::requests::ImagePosition {
                owner_kind: "note",
                owner_position: 1,
                embed_position: 1,
                line: 2,
            },
            super::requests::ImagePosition {
                owner_kind: "note",
                owner_position: 2,
                embed_position: 1,
                line: 3,
            }
        ]
    );

    let (_, _, requirement_image) = request_image_for_task(
        &vault.dir.path().join("vault"),
        "agents",
        "work:image",
        &request.digest,
        2,
    )
    .expect("requirement image");
    assert_eq!(requirement_image.positions[0].owner_kind, "requirement");
    assert_eq!(requirement_image.positions[0].owner_position, 1);
    assert_eq!(requirement_image.positions[0].line, 4);

    let too_large = vault.dir.path().join("vault/img/large.png");
    fs::write(&too_large, vec![0; MAX_REQUEST_IMAGE_BYTES as usize + 1])
        .expect("large synthetic image");
    vault.write(
        "large.md",
        "- [ ] #task Large ![[img/large.png]] #agent ^large\n",
    );
    let large = vault.one("large:large");
    let error = request_image_for_task(
        &vault.dir.path().join("vault"),
        "agents",
        "large:large",
        &large.digest,
        1,
    )
    .expect_err("large output is refused before buffering");
    assert_eq!(error.code, "image_too_large");
}

#[test]
fn image_export_rejects_stale_digests_bad_indexes_and_unsafe_targets() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Unsafe ![[../outside.png]] ![[/absolute.png]] ![[.hidden.png]] #agent ^unsafe\n",
    );
    let request = vault.one("work:unsafe");
    for (index, code) in [
        (1, "image_path_invalid"),
        (2, "image_path_invalid"),
        (3, "image_path_invalid"),
    ] {
        let error = request_image_for_task(
            &vault.dir.path().join("vault"),
            "agents",
            "work:unsafe",
            &request.digest,
            index,
        )
        .expect_err("unsafe image target is refused");
        assert_eq!(error.code, code, "image {index}: {error:?}");
    }
    let bad_index = request_image_for_task(
        &vault.dir.path().join("vault"),
        "agents",
        "work:unsafe",
        &request.digest,
        0,
    )
    .expect_err("indexes are one based");
    assert_eq!(bad_index.code, "image_index_invalid");
    let malformed_digest = request_image_for_task(
        &vault.dir.path().join("vault"),
        "agents",
        "work:unsafe",
        "short",
        1,
    )
    .expect_err("digest format is checked");
    assert_eq!(malformed_digest.code, "invalid_digest");

    vault.write(
        "work.md",
        "- [ ] #task Edited after read ![[../outside.png]] #agent ^unsafe\n",
    );
    let stale = request_image_for_task(
        &vault.dir.path().join("vault"),
        "agents",
        "work:unsafe",
        &request.digest,
        1,
    )
    .expect_err("stale task snapshot is refused");
    assert_eq!(stale.code, "digest_mismatch");
    assert_eq!(stale.exit_code, 3);
}

#[cfg(unix)]
#[test]
fn image_export_rejects_symlink_escape_ambiguous_basename_and_missing_file() {
    use std::os::unix::fs::symlink;

    let vault = Fixture::new();
    let outside = vault.dir.path().join("outside.png");
    fs::write(&outside, b"outside bytes").expect("outside image");
    symlink(&outside, vault.dir.path().join("vault/escape.png"))
        .expect("outside image symlink");
    for (dir, path) in [("a", "same.png"), ("b", "same.png")] {
        let target = vault.dir.path().join("vault").join(dir).join(path);
        fs::create_dir_all(target.parent().expect("image parent"))
            .expect("image directory");
        fs::write(target, dir.as_bytes()).expect("image bytes");
    }
    fs::create_dir_all(vault.dir.path().join("vault/folder/image.png"))
        .expect("non-file image target directory");
    vault.write(
        "work.md",
        "- [ ] #task Paths ![[escape.png]] ![[same.png]] ![[missing.png]] ![[folder/image.png]] ![[%2e%2e/outside.png]] #agent ^paths\n",
    );
    let request = vault.one("work:paths");
    for (index, code) in [
        (1, "image_path_invalid"),
        (2, "image_ambiguous"),
        (3, "image_not_found"),
        (4, "image_not_regular"),
        (5, "image_path_invalid"),
    ] {
        let error = request_image_for_task(
            &vault.dir.path().join("vault"),
            "agents",
            "work:paths",
            &request.digest,
            index,
        )
        .expect_err("unsafe or missing path is refused");
        assert_eq!(error.code, code, "image {index}: {error:?}");
    }
}

#[test]
fn snapshot_reqs_show_semantic_text_and_an_optional_birth_minute() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Ship it #agent [created:: 2026-12-01] ^ship\n  \
           - [ ] born with it\n  \
           - [ ] added later [created_at:: 2026-12-14T09:05] ^later\n  \
           - [ ] *2026-12-14 18:33* — converted note\n  \
           - [ ] broken [created_at:: soon]\n",
    );
    let request = vault.one("work:ship");
    let reqs: Vec<(&str, Option<&str>)> = request
        .snapshot
        .reqs
        .iter()
        .map(|req| (req.text.as_str(), req.created_at.as_deref()))
        .collect();
    assert_eq!(
        reqs,
        [
            ("born with it", None),
            ("added later", Some("2026-12-14T09:05")),
            ("converted note", None),
            ("broken [created_at:: soon]", None),
        ]
    );
    let json = serde_json::to_value(&request.snapshot).expect("snapshot json");
    assert!(json["reqs"][0].get("created_at").is_none(), "{json}");
    assert_eq!(json["reqs"][1]["created_at"], "2026-12-14T09:05", "{json}");
    assert_eq!(json["reqs"][1]["text"], "added later", "{json}");
}

#[test]
fn titles_strip_tags_and_agent_links_only() {
    assert_eq!(
        snapshot_title(
            "Ship #agent the [[work|Work]] fix [[agents/2026/x|🤖 x]] #a/b C# ok #2026",
            "agents/"
        ),
        "Ship the [[work|Work]] fix C# ok #2026"
    );
    assert_eq!(snapshot_title("#agent", "agents/"), "(untitled)");
    assert_eq!(
        snapshot_title("Keep ![[agents/2026/x.png]] embeds", "agents/"),
        "Keep ![[agents/2026/x.png]] embeds"
    );
}

#[test]
fn parent_chain_walks_parents_with_aliases_and_sase_project() {
    let vault = Fixture::new();
    vault.write(
        "life.md",
        "---\ntype: \"[[area]]\"\nproject_name_aliases: [\"me\", \"self\"]\n---\n",
    );
    vault.write(
        "projects/bob-cli.md",
        "---\ntype: \"[[project]]\"\nstatus: wip\nparent: \"[[life]]\"\nsase_project: bob-cli\n---\n\
         - [ ] #task Chained #agent ^chained\n",
    );
    vault.write(
        "loop-a.md",
        "---\nparent: \"[[loop-b]]\"\n---\n- [ ] #task Looped #agent ^looped\n",
    );
    vault.write("loop-b.md", "---\nparent: \"[[loop-a]]\"\n---\n");
    vault.write(
        "orphan.md",
        "---\nparent: \"[[gone]]\"\n---\n- [ ] #task Orphan #agent ^orphan\n",
    );
    let scan =
        scan_requests(&vault.dir.path().join("vault"), "agents").expect("scan");
    let chain = |title: &str| {
        find(&scan.requests, title)
            .parent_chain
            .iter()
            .map(|entry| {
                (
                    entry.stem.as_str(),
                    entry.kind,
                    entry.project_name_aliases.join(","),
                    entry.sase_project.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        chain("Chained"),
        [
            (
                "bob-cli",
                "project",
                String::new(),
                Some("bob-cli".to_owned())
            ),
            ("life", "area", "me,self".to_owned(), None),
        ]
    );
    assert_eq!(
        chain("Looped"),
        [
            ("loop-a", "note", String::new(), None),
            ("loop-b", "note", String::new(), None),
        ]
    );
    assert_eq!(chain("Orphan"), [("orphan", "note", String::new(), None)]);
    assert!(
        scan.warnings
            .iter()
            .any(|warning| warning.contains("orphan.md")
                && warning.contains("[[gone]]")),
        "{:?}",
        scan.warnings
    );
    assert_eq!(
        find(&scan.requests, "Chained").residence,
        "projects/bob-cli.md"
    );
}

#[test]
fn json_schema_snapshot() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "---\ntype: \"[[area]]\"\nsase_project: bob-cli\n---\n\
         - [*] #task Snapshot me #agent ^snap\n  \
           - a note\n",
    );
    let request = vault.one("work:snap");
    assert_eq!(request.note_revision.len(), 16);
    // The block's own `^snap` is not intent.
    assert_ne!(request.intent_digest, request.digest);
    let value = serde_json::to_value(&request).expect("serialize");
    assert_eq!(
        value,
        json!({
            "locator": "work.md#^snap",
            "block_id": "snap",
            "residence": "work.md",
            "line": 5,
            "digest": request.digest,
            "occurrence": 0,
            "note_revision": request.note_revision,
            "intent_digest": request.intent_digest,
            "lane": "next",
            "status_symbol": "*",
            "blocked_reason": null,
            "eligible": true,
            "mode": "agent",
            "parent_chain": [{
                "stem": "work",
                "path": "work.md",
                "kind": "area",
                "project_name_aliases": [],
                "sase_project": "bob-cli",
            }],
            "sase_block": {
                "state": "absent",
                "text": null,
                "line": null,
                "revision": null,
                "diagnostics": [],
            },
            "snapshot": {
                "title": "Snapshot me",
                "reqs": [],
                "notes": [{"stamp": null, "signer": null, "depth": 1, "text": "a note"}],
                "images": [],
            },
            "flags": {"gmail": false, "recurring": false, "prj_line": false},
            "agent_links": [],
        })
    );
}
