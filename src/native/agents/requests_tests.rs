//! `bob agents requests` record tests over fixture vaults: lane selection,
//! block digests, flags, locators, Blocked reasons, the snapshot, the
//! parent chain, and the JSON schema.

use std::{ffi::OsStr, fs, path::PathBuf};

use serde_json::json;

use super::requests::{
    request_for_note_line, request_for_task, request_with_mail, scan_requests,
    scan_requests_and_blocks, snapshot_title, ExportKind, MailEntry, Request,
    MAX_REQUEST_ATTACHMENT_BYTES,
};
use super::waits::WaitRule;
use crate::native::env::TestEnvGuard;

pub(super) struct Fixture {
    pub(super) dir: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    /// A vault with no config file: `agents.writer` is unset.
    pub(super) fn new() -> Self {
        Self::with_config(None)
    }

    /// A vault whose `agents.writer` names this host, as an export requires.
    fn writer() -> Self {
        Self::with_config(Some("agents:\n  writer: bob-requests-test\n"))
    }

    pub(super) fn with_config(contents: Option<&str>) -> Self {
        let dir = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(dir.path().join("vault")).expect("vault dir");
        let cache = dir.path().join("cache");
        let config = dir.path().join("config.yml");
        if let Some(contents) = contents {
            fs::write(&config, contents).expect("write config");
        }
        let env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache.as_os_str())),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_NO_CACHE", None),
            ("BOB_NOW", Some(OsStr::new("2026-12-15 09:00"))),
            ("HOSTNAME", Some(OsStr::new("bob-requests-test"))),
            ("TZ", Some(OsStr::new("UTC"))),
        ]);
        Self { dir, _env: env }
    }

    pub(super) fn root(&self) -> PathBuf {
        self.dir.path().join("vault")
    }

    pub(super) fn configure(&self, contents: &str) {
        fs::write(self.dir.path().join("config.yml"), contents)
            .expect("write config");
    }

    pub(super) fn write(&self, relative: &str, contents: &str) {
        let path = self.dir.path().join("vault").join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, contents).expect("write note");
    }

    fn scan(&self) -> Vec<Request> {
        scan_requests(
            &self.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
        )
        .expect("scan")
        .requests
    }

    fn scan_with_blocks(&self) -> Vec<Request> {
        scan_requests_and_blocks(
            &self.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
        )
        .expect("scan")
        .requests
    }

    pub(super) fn one(&self, locator: &str) -> Request {
        request_for_task(
            &self.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
            locator,
        )
        .expect("one task")
        .0
    }

    /// The emails one task links, after checking that asking for them changes
    /// nothing else in its record.
    fn mail(&self, locator: &str) -> Vec<MailEntry> {
        let (request, mail, _) = request_with_mail(
            &self.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
            locator,
        )
        .expect("one task with mail");
        assert_eq!(request, self.one(locator), "{locator}");
        assert_eq!(request.flags.gmail, !mail.is_empty(), "{locator}");
        mail
    }

    /// Path and error code of each email one task links.
    fn mail_paths(&self, locator: &str) -> Vec<(String, Option<&'static str>)> {
        self.mail(locator)
            .into_iter()
            .map(|entry| (entry.path, entry.error.map(|error| error.code)))
            .collect()
    }
}

/// A made-up saved email.
fn saved_mail(title: &str, who: &str, thread: &str, body: &str) -> String {
    format!(
        "---\ntype: \"[[mail]]\"\ntitle: {title}\nwho: {who}\n\
         updated: '2026-12-14T08:30:00+00:00'\ngmail_thread_id: {thread}\n\
         content: untrusted-email\n---\n\n{body}\n"
    )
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
fn mixed_tag_order_reports_the_retired_mode_and_keeps_the_recipe() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Agent then plan #agent #agent_plan ^ap\n\
         \t```sase\n\
         \t#plan\n\
         \t```\n\
         - [ ] #task Plan then agent #agent_plan #agent ^pa\n\
         - [ ] #task Agent then research #agent #agent_research ^ar\n\
         - [ ] #task Research then agent #agent_research #agent ^ra\n\
         - [?] #task Blocked mixed #agent #agent_plan [scheduled:: 2027-01-05] ^held\n\
         - [ ] #task Both retired #agent_plan #agent_research ^both\n\
         - [ ] #task Mixed case #AGENT #AGENT_PLAN ^case\n\
         - [ ] #task Code decoy `#agent_plan` #agent ^code\n\
         - [ ] #task Near miss #agents #agent-plan ^near\n\
         - [x] #task Closed mixed #agent #agent_plan ^done\n",
    );
    let requests = vault.scan();
    assert_eq!(
        titles(&requests),
        [
            "Agent then plan",
            "Plan then agent",
            "Agent then research",
            "Research then agent",
            "Blocked mixed",
            "Both retired",
            "Mixed case",
            "Code decoy `#agent_plan`",
        ]
    );
    let modes: Vec<(&str, Option<&str>, &str)> = requests
        .iter()
        .map(|request| {
            (
                request.snapshot.title.as_str(),
                request.mode,
                request.sase_block.state,
            )
        })
        .collect();
    assert_eq!(
        modes,
        [
            ("Agent then plan", Some("agent_plan"), "present"),
            ("Plan then agent", Some("agent_plan"), "absent"),
            ("Agent then research", Some("agent_research"), "absent"),
            ("Research then agent", Some("agent_research"), "absent"),
            ("Blocked mixed", Some("agent_plan"), "absent"),
            ("Both retired", Some("agent_plan"), "absent"),
            ("Mixed case", Some("agent_plan"), "absent"),
            ("Code decoy `#agent_plan`", Some("agent"), "absent"),
        ]
    );
    let recipe = find(&requests, "Agent then plan");
    assert_eq!(recipe.sase_block.text.as_deref(), Some("#plan"));
    assert!(recipe.eligible);
    let blocked = find(&requests, "Blocked mixed");
    assert!(!blocked.eligible);
    assert_eq!(blocked.lane, "blocked");

    let closed = vault.one("work:done");
    assert_eq!(
        (closed.lane, closed.mode, closed.eligible),
        ("done", Some("agent_plan"), false)
    );
    let near = vault.one("work:near");
    assert_eq!((near.lane, near.mode), ("ready", None));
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
fn untagged_tasks_with_a_sase_block_are_listed_only_on_request() {
    let vault = Fixture::new();
    // No `#agent` anywhere, so only the fence makes Bob read this note.
    vault.write(
        "drafts.md",
        "- [ ] #task Plain ^plain\n\
         - [?] #task Held ^held\n\
         \t~~~ SASE @apollo\n\
         \t#plan\n\
         \t~~~\n\
         - [x] #task Finished ^finished\n\
         \t```sase\n\
         \t#plan\n\
         \t```\n\
         - [ ] #task Empty ^empty\n\
         \t```sase\n\
         \t```\n\
         - [ ] #task Nested ^nested\n\
         \t- a note\n\
         \t\t```sase\n\
         \t\t#plan\n\
         \t\t```\n\
         - [*] #task Unclosed ^unclosed\n\
         \t```sase\n\
         \t#plan\n",
    );
    vault.write(
        "work.md",
        "- [/] #task In review [[agents/2026/sase-k3|🤖 sase-k3]] ^review\n\
         \t- ```sase\n\
         \t  #for:sase-7qd\n\
         \t  ```\n\
         - [ ] #task Asked for #agent ^asked\n\
         \t```sase\n\
         \t#plan\n\
         \t```\n\
         - [ ] #task No block #agent ^bare\n",
    );

    let tagged = vault.scan();
    assert_eq!(titles(&tagged), ["Asked for", "No block"]);
    let all = vault.scan_with_blocks();
    assert_eq!(
        titles(&all),
        ["Held", "Unclosed", "In review", "Asked for", "No block"]
    );
    // A tagged task reads the same in both lists, and an untagged one the
    // same as when it is asked for by name.
    for request in &tagged {
        assert_eq!(find(&all, &request.snapshot.title), request);
    }
    let block = |title: &str| {
        let request = find(&all, title);
        assert_eq!(request.mode, None, "{title}");
        assert_eq!(request, &vault.one(&request.locator), "{title}");
        (request.sase_block.state, request.sase_block.text.as_deref())
    };
    assert_eq!(block("Held"), ("present", Some("#plan")));
    assert_eq!(block("Unclosed"), ("invalid", None));
    assert_eq!(block("In review"), ("present", Some("#for:sase-7qd")));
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
    let snapshot = serde_json::to_value(&request.snapshot).unwrap();
    assert_eq!(snapshot["rows"], json!([]));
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
fn a_named_machine_is_present_and_changes_intent_digest() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Exact #agent ^exact\n\
         \t```sase\n\
         \t#plan\n\
         \t```\n",
    );
    let hostless = vault.one("work:exact");
    assert_eq!(hostless.sase_block.state, "present");
    assert_eq!(hostless.sase_block.text.as_deref(), Some("#plan"));

    vault.write(
        "work.md",
        "- [ ] #task Exact #agent ^exact\n\
         \t```sase @apollo\n\
         \t#plan\n\
         \t```\n",
    );
    let named = vault.one("work:exact");
    assert_eq!(named.sase_block.state, "present");
    assert_eq!(named.sase_block.text.as_deref(), Some("#plan"));
    assert!(named.sase_block.revision.is_some());
    assert_eq!(named.sase_block.line, Some(2));
    assert!(named.sase_block.diagnostics.is_empty());
    assert_ne!(named.digest, hostless.digest);
    assert_ne!(named.intent_digest, hostless.intent_digest);

    vault.write(
        "work.md",
        "- [ ] #task Exact #agent ^exact\n\
         \t```sase @apollo\n\
         \t```\n",
    );
    let machine_only = vault.one("work:exact");
    assert_eq!(machine_only.sase_block.state, "present");
    assert_eq!(machine_only.sase_block.text.as_deref(), Some(""));
    assert!(machine_only.sase_block.diagnostics.is_empty());
    assert_ne!(machine_only.digest, hostless.digest);
    assert_ne!(machine_only.intent_digest, hostless.intent_digest);
}

#[test]
fn renaming_a_machine_keeps_the_intent_of_its_tasks() {
    let config = |row: &str| {
        format!(
            "agents:\n  writer: athena\n  machines:\n    \
             - {{name: athena, label: home, color: blue}}\n    \
             - {{{row}, label: MacBook, color: green}}\n"
        )
    };
    let task = |machine: &str| {
        format!(
            "- [ ] #task Exact #agent ^exact\n\
             \t```sase @{machine}\n\
             \t#plan\n\
             \t```\n"
        )
    };
    let vault = Fixture::with_config(Some(&config(
        "name: mac, hosts: [bob-requests-test]",
    )));
    vault.write("work.md", &task("mac"));
    let old = vault.one("work:exact");
    assert_eq!(old.machine.name.as_deref(), Some("mac"));
    assert!(old.machine.known && old.machine.owned);

    vault.configure(&config("name: hypnos, hosts: [mac, bob-requests-test]"));
    let renamed = vault.one("work:exact");
    assert_eq!(renamed.machine.name.as_deref(), Some("hypnos"));
    assert_eq!(renamed.machine.owner.as_deref(), Some("hypnos"));
    assert_eq!(renamed.machine.source, "block");
    assert!(renamed.machine.known && renamed.machine.owned);
    // Only the owner's name is new. The rest, digests included, is the same.
    let mut same = renamed.clone();
    same.machine = old.machine.clone();
    assert_eq!(same, old);
    assert!(old.sase_block.revision.is_some());

    // An edit of the opener is an edit, even to the same machine.
    vault.write("work.md", &task("hypnos"));
    let edited = vault.one("work:exact");
    assert_eq!(edited.machine, renamed.machine);
    assert_eq!(edited.sase_block.revision, renamed.sase_block.revision);
    assert_ne!(edited.intent_digest, renamed.intent_digest);
    assert_ne!(edited.digest, renamed.digest);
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
fn an_answer_never_changes_what_a_request_asks_for() {
    let vault = Fixture::new();
    let task = "- [ ] #task How do I pair? #agent ^pair\n";
    let rest = "\t- [ ] Works on the laptop\n\t- A note. TODO: check it\n";
    vault.write("work.md", &format!("{task}{rest}"));
    let base = vault.one("work:pair");

    for answer in [
        "\t- 🅰️ **ANSWER:** *2026-12-22 19:30* — Yes.\n",
        "\t- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Yes, see [[work]]. TODO: more · [[question/pair|❓ record]]\n\
         \t\t- A detail with ![[shot.png]].\n\
         \t\t- [ ] TODO: a step\n\
         \n\
         \t\t```sh\n\
         \t\tbob pair\n\
         \t\t```\n",
        "\t- 🅰️ **ANSWER:** One.\n\t- 🅰️ **ANSWER:** Two.\n",
    ] {
        for note in [
            format!("{task}{answer}{rest}"),
            format!("{task}{rest}{answer}"),
        ] {
            vault.write("work.md", &note);
            let answered = vault.one("work:pair");
            assert_eq!(answered.intent_digest, base.intent_digest, "{note}");
            assert_ne!(answered.digest, base.digest, "{note}");
            assert_eq!(answered.todo_count, base.todo_count, "{note}");
            assert_eq!(
                json!(answered.snapshot),
                json!(base.snapshot),
                "{note}"
            );
        }
    }

    // The same words anywhere else are part of what the task asks for.
    for (note, why) in [
        (
            format!("{task}\t- See:\n\t\t- 🅰️ **ANSWER:** Yes.\n{rest}"),
            "under a note",
        ),
        (
            format!("{task}\t- **ANSWER:** Yes.\n{rest}"),
            "without the emoji",
        ),
    ] {
        vault.write("work.md", &note);
        assert_ne!(
            vault.one("work:pair").intent_digest,
            base.intent_digest,
            "{why}"
        );
    }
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
fn every_way_to_link_an_email_is_flagged_and_returns_that_email() {
    let vault = Fixture::new();
    let lantern = saved_mail(
        "Lantern quote",
        "Pat Example",
        "00aa11bb22cc33dd",
        "# Lantern quote\n\nMade-up body #agent",
    );
    vault.write("mail/2026/lantern-quote.md", &lantern);
    // Saved mail that moved out of the mail folder is still mail.
    vault.write(
        "keep/kite-order.md",
        &saved_mail("Kite order", "Sam Example", "00ee", "Second body"),
    );
    vault.write("plan.md", "---\ntype: \"[[project]]\"\n---\nNot mail\n");
    vault.write(
        "work.md",
        "- [ ] #task By path #agent [[mail/2026/lantern-quote|Lantern]] ^path\n\
         - [ ] #task In a bullet #agent ^bullet\n\
         \t- a note\n\
         \t- [[lantern-quote]]\n\
         - [ ] #task By name [[Lantern-Quote#^m-1|Fix `it`]] #agent ^name\n\
         - [ ] #task In a numbered item #agent ^numbered\n\
         \t1. [[lantern-quote]]\n\
         - [ ] #task Moved [[kite-order]] #agent ^moved\n\
         - [ ] #task Many [[kite-order]] [[lantern-quote]] [[kite-order|K]] #agent ^many\n\
         \t- [[mail/2026/lantern-quote]]\n\
         - [ ] #task Struck ~~[[kite-order]]~~ #agent ^struck\n",
    );
    let entry = MailEntry {
        path: "mail/2026/lantern-quote.md".to_owned(),
        title: Some("Lantern quote".to_owned()),
        sender: Some("Pat Example".to_owned()),
        thread_id: Some("00aa11bb22cc33dd".to_owned()),
        updated: Some("2026-12-14T08:30:00+00:00".to_owned()),
        text: Some("# Lantern quote\n\nMade-up body #agent".to_owned()),
        error: None,
    };
    for id in ["path", "bullet", "name", "numbered"] {
        assert_eq!(vault.mail(&format!("work:{id}")), [entry.clone()], "{id}");
    }
    let kite = ("keep/kite-order.md".to_owned(), None);
    assert_eq!(vault.mail_paths("work:moved"), [kite.clone()]);
    assert_eq!(vault.mail_paths("work:struck"), [kite.clone()]);
    assert_eq!(
        vault.mail_paths("work:many"),
        [kite, ("mail/2026/lantern-quote.md".to_owned(), None)],
        "each email once, in source order"
    );
    let requests = vault.scan();
    assert_eq!(requests.len(), 7);
    assert!(requests.iter().all(|request| request.flags.gmail));
}

#[test]
fn a_mention_of_an_email_does_not_make_a_gmail_task() {
    let vault = Fixture::new();
    let mail = saved_mail("Lantern quote", "Pat Example", "00aa", "Body");
    vault.write("mail/2026/lantern-quote.md", &mail);
    vault.write("mail.md", "The hub note\n");
    vault.write("plan.md", "---\ntitle: Lantern quote\n---\nNot mail\n");
    vault.write(
        "work.md",
        "- [ ] #task Prose #agent ^prose\n\
         \t- see [[lantern-quote]] for context\n\
         - [ ] #task Nested #agent ^nested\n\
         \t- a note\n\
         \t\t- [[lantern-quote]]\n\
         - [ ] #task Embed ![[lantern-quote]] #agent ^embed\n\
         \t- ![[lantern-quote]]\n\
         - [ ] #task Code `[[lantern-quote]]` #agent ^code\n\
         \t```\n\
         \t- [[lantern-quote]]\n\
         \t```\n\
         - [ ] #task Struck bullet #agent ^struck\n\
         \t- ~~[[lantern-quote]]~~\n\
         - [ ] #task Not mail [[plan]] [[mail]] [[absent]] #agent ^other\n",
    );
    for id in ["prose", "nested", "embed", "code", "struck", "other"] {
        assert_eq!(vault.mail(&format!("work:{id}")), [], "{id}");
    }
}

#[test]
fn an_email_that_cannot_be_read_is_an_entry_with_an_error() {
    let vault = Fixture::new();
    vault.write("mail/2026/damaged.md", "---\ntitle: [oops\n---\nBody\n");
    vault.write("mail/2026/twin.md", &saved_mail("One", "Pat", "00aa", "A"));
    vault.write("twin.d/twin.md", "Not mail\n");
    for path in ["mail/2026/garbled.md", "keep/garbled-too.md"] {
        vault.write(path, "");
        fs::write(vault.dir.path().join("vault").join(path), b"\xff\xfe")
            .expect("write bytes");
    }
    vault.write(
        "work.md",
        "- [ ] #task Gone [[mail/2026/gone|Pay me]] #agent ^gone\n\
         - [ ] #task Damaged [[damaged]] #agent ^damaged\n\
         - [ ] #task Twin [[twin]] #agent ^twin\n\
         - [ ] #task Garbled [[garbled]] [[garbled-too]] #agent ^garbled\n",
    );
    let bad = |path: &str, code| (path.to_owned(), Some(code));
    assert_eq!(
        vault.mail_paths("work:gone"),
        [bad("mail/2026/gone", "mail_note_missing")]
    );
    assert_eq!(
        vault.mail_paths("work:damaged"),
        [bad("mail/2026/damaged.md", "mail_note_invalid")]
    );
    assert_eq!(
        vault.mail_paths("work:twin"),
        [bad("twin", "mail_note_ambiguous")]
    );
    assert_eq!(
        vault.mail_paths("work:garbled"),
        [
            bad("mail/2026/garbled.md", "mail_note_unreadable"),
            bad("keep/garbled-too.md", "mail_note_unreadable"),
        ]
    );
    let gone = &vault.mail("work:gone")[0];
    assert_eq!((&gone.title, &gone.text), (&None, &None));
}

#[test]
fn link_targets_count_as_mail_wherever_the_email_is_saved() {
    let vault = Fixture::new();
    let mail = saved_mail("Lantern quote", "Pat Example", "00aa", "Body");
    vault.write("mail/2026/lantern-quote.md", &mail);
    vault.write("keep/kite-order.md", &mail);
    vault.write("plan.md", "Not mail\n");
    vault.write(
        "work.md",
        "- [ ] #task Look into it #agent ^look\n\
         \t- see [[lantern-quote|One]] [[kite-order|Two]] \
         [Three](keep/kite-order.md) [[mail/2026/gone|Four]] [[plan|Five]]\n",
    );
    let request = vault.one("work:look");
    assert!(!request.flags.gmail, "a mention is not a Gmail Task");
    let snapshot = serde_json::to_value(request.snapshot).unwrap();
    let mail: Vec<(&str, bool)> = snapshot["rows"][0]["parts"]
        .as_array()
        .expect("parts")
        .iter()
        .filter(|part| part["t"] == "link")
        .map(|part| {
            (
                part["display"].as_str().expect("display"),
                part["target"]["mail"].as_bool().expect("mail"),
            )
        })
        .collect();
    assert_eq!(
        mail,
        [
            ("One", true),
            ("Two", true),
            ("Three", true),
            ("Four", true),
            ("Five", false),
        ]
    );
}

#[test]
fn a_request_tag_in_a_link_label_starts_nothing() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Read [[mail/2026/a|Ask #agent to pay]] ^label\n\
         - [ ] #task Read [[mail/2026/a|Ask #agent_plan to pay]] #agent ^real\n",
    );
    let requests = vault.scan();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].block_id.as_deref(), Some("real"));
    assert_eq!(requests[0].mode, Some("agent"));
    assert_eq!(vault.one("work:label").mode, None);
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
        request_for_task(&root, "agents", &WaitRule::default(), locator)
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
    let missing = request_for_task(
        &root.join("nope"),
        "agents",
        &WaitRule::default(),
        "work:a",
    )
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
        let from_line = request_for_note_line(
            &root,
            "agents",
            &WaitRule::default(),
            "work",
            line,
        )
        .expect("note and line resolve")
        .0;
        let from_locator = request_for_task(
            &root,
            "agents",
            &WaitRule::default(),
            &from_line.locator,
        )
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
        request_for_note_line(&root, "agents", &WaitRule::default(), note, line)
            .expect_err(note)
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
        let found = request_for_note_line(
            &alias,
            "agents",
            &WaitRule::default(),
            "work",
            1,
        )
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
        &WaitRule::default(),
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
    assert!(request_for_task(
        &root,
        "agents",
        &WaitRule::default(),
        "work:trap"
    )
    .is_err());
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
    let vault = Fixture::writer();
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

    let (_, _, image) = ExportKind::Image
        .read(
            &vault.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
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
            super::requests::ExportPosition {
                owner_kind: "title",
                owner_position: 1,
                embed_position: 1,
                line: 1,
            },
            super::requests::ExportPosition {
                owner_kind: "note",
                owner_position: 1,
                embed_position: 1,
                line: 2,
            },
            super::requests::ExportPosition {
                owner_kind: "note",
                owner_position: 2,
                embed_position: 1,
                line: 3,
            }
        ]
    );

    let (_, _, requirement_image) = ExportKind::Image
        .read(
            &vault.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
            "work:image",
            &request.digest,
            2,
        )
        .expect("requirement image");
    assert_eq!(requirement_image.positions[0].owner_kind, "requirement");
    assert_eq!(requirement_image.positions[0].owner_position, 1);
    assert_eq!(requirement_image.positions[0].line, 4);

    let too_large = vault.dir.path().join("vault/img/large.png");
    fs::write(
        &too_large,
        vec![0; MAX_REQUEST_ATTACHMENT_BYTES as usize + 1],
    )
    .expect("large synthetic image");
    vault.write(
        "large.md",
        "- [ ] #task Large ![[img/large.png]] #agent ^large\n",
    );
    let large = vault.one("large:large");
    let error = ExportKind::Image
        .read(
            &vault.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
            "large:large",
            &large.digest,
            1,
        )
        .expect_err("large output is refused before buffering");
    assert_eq!(error.code, "image_too_large");
}

/// Bob's own rows are not part of a request, and neither is a refusal row
/// that tidy once filed as a note. Other notes that start like one are.
#[test]
fn a_snapshot_leaves_out_warning_rows_and_filed_refusals() {
    let vault = Fixture::writer();
    let filed = "\t\t- ⚠️ AGENT: busy · wait\n";
    let with = |filed: &str| {
        format!(
            concat!(
                "- [?] #task Mirror #agent ^mirror\n",
                "\t- ⚠️ AGENT: busy · wait\n",
                "\t- ⚠️ **GMAIL ROUTE:** `#/x` unknown ![[img/x.png]]\n",
                "\t- ⚠️ **KEEP ROUTE:** No project\n",
                "\t- [ ] First\n",
                "\t- **Notes**\n",
                "\t\t- Before\n",
                "{filed}",
                "\t\t- After ![[img/a.png]]\n",
                "\t\t- ⚠️ AGENT: ask who owns this\n",
            ),
            filed = filed,
        )
    };
    for path in ["img/a.png", "img/x.png"] {
        vault.write(path, "image");
    }
    vault.write("work.md", &with(""));
    let clean = vault.one("work:mirror");
    vault.write("work.md", &with(filed));
    let request = vault.one("work:mirror");
    assert_eq!(request.intent_digest, clean.intent_digest);
    assert_ne!(request.digest, clean.digest);
    let snapshot = serde_json::to_value(&request.snapshot).unwrap();
    let texts: Vec<_> = snapshot["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        texts,
        [
            "Before",
            "After ![[img/a.png]]",
            "⚠️ AGENT: ask who owns this"
        ]
    );
    let roles: Vec<_> = snapshot["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["role"].as_str().unwrap(), row["id"].as_str().unwrap()))
        .collect();
    assert_eq!(
        roles,
        [
            ("req", "r1"),
            ("drawer", "r2"),
            ("note", "r3"),
            ("note", "r4"),
            ("note", "r5"),
        ]
    );
    // The image is on the second note, in the ninth line of the file.
    assert_eq!(request.snapshot.images, ["img/a.png"]);
    for kind in [ExportKind::Image, ExportKind::Attachment] {
        let (_, _, image) = kind
            .read(
                &vault.dir.path().join("vault"),
                "agents",
                &WaitRule::default(),
                "work:mirror",
                &request.digest,
                1,
            )
            .expect("the image of the second note");
        assert_eq!(
            image.positions,
            [super::requests::ExportPosition {
                owner_kind: "note",
                owner_position: 2,
                embed_position: 1,
                line: 9,
            }]
        );
    }
}

#[test]
fn image_export_rejects_stale_digests_bad_indexes_and_unsafe_targets() {
    let vault = Fixture::writer();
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
        let error = ExportKind::Image
            .read(
                &vault.dir.path().join("vault"),
                "agents",
                &WaitRule::default(),
                "work:unsafe",
                &request.digest,
                index,
            )
            .expect_err("unsafe image target is refused");
        assert_eq!(error.code, code, "image {index}: {error:?}");
    }
    let bad_index = ExportKind::Image
        .read(
            &vault.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
            "work:unsafe",
            &request.digest,
            0,
        )
        .expect_err("indexes are one based");
    assert_eq!(bad_index.code, "image_index_invalid");
    let malformed_digest = ExportKind::Image
        .read(
            &vault.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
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
    let stale = ExportKind::Image
        .read(
            &vault.dir.path().join("vault"),
            "agents",
            &WaitRule::default(),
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

    let vault = Fixture::writer();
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
    let snapshot = serde_json::to_value(&request.snapshot).unwrap();
    for entry in snapshot["attachments"].as_array().unwrap() {
        assert_ne!(entry["status"], "resolved");
        assert!(entry.get("path").is_none());
        assert!(entry.get("size_bytes").is_none());
    }
    for (index, code) in [
        (1, "image_path_invalid"),
        (2, "image_ambiguous"),
        (3, "image_not_found"),
        (4, "image_not_regular"),
        (5, "image_path_invalid"),
    ] {
        let error = ExportKind::Image
            .read(
                &vault.dir.path().join("vault"),
                "agents",
                &WaitRule::default(),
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
    let scan = scan_requests(
        &vault.dir.path().join("vault"),
        "agents",
        &WaitRule::default(),
    )
    .expect("scan");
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
            "question": null,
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
            "todo_count": 0,
            "todos": [],
            "snapshot": {
                "title": "Snapshot me",
                "reqs": [],
                "notes": [{"stamp": null, "signer": null, "depth": 1, "text": "a note"}],
                "images": [],
                "title_parts": [{"t": "text", "text": "Snapshot me"}],
                "rows": [{"id": "r1", "parent": null, "depth": 1, "role": "note",
                    "parts": [{"t": "text", "text": "a note"}]}],
                "attachments": [],
                "metadata": {"tags": []},
                "relations": [],
            },
            "flags": {"gmail": false, "recurring": false, "prj_line": false},
            "agent_links": [],
            "logged_runs": [],
            "machine": {
                "name": null,
                "source": "default",
                "known": false,
                "owner": null,
                "owned": false,
            },
        })
    );
}

/// A task with a TODO in every kind of row that counts, and one in a row
/// that does not.
const TODO_BLOCK: &str = "- [ ] #task TODO: pick a host #agent ^host\n\
    \t```sase\n\
    \tTODO: pick a model\n\
    \t```\n\
    \t- [ ] TODO(bryan): name it\n\
    \t- *2026-12-22 09:15* — TODO\n\
    \t- ⚠️ AGENT: TODO: refused · fix it\n";

#[test]
fn todos_are_reported_for_listed_untagged_and_closed_tasks() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        &format!(
            "{TODO_BLOCK}\
             - [ ] #task Untagged ^plain\n\t- TODO: loose\n\
             - [x] #task Done #agent ^done\n\t- TODO: too late\n\
             - [?] #task Clean #agent ^clean\n"
        ),
    );
    let todos = json!([
        {"line": 1, "kind": "title", "header": "TODO:", "text": "pick a host #agent"},
        {"line": 3, "kind": "sase-block", "header": "TODO:", "text": "pick a model"},
        {"line": 5, "kind": "req", "header": "TODO(bryan):", "text": "name it"},
        {"line": 6, "kind": "note", "header": "TODO", "text": ""},
    ]);
    let listed = vault.scan();
    assert_eq!(listed.len(), 2, "TODOs never change what is listed");
    let host = serde_json::to_value(&listed[0]).expect("serialize");
    assert_eq!((&host["todo_count"], &host["todos"]), (&json!(4), &todos));
    assert_eq!(host["eligible"], true);
    assert_eq!((listed[1].todo_count, listed[1].todos.len()), (0, 0));

    assert_eq!(vault.one("work:host"), listed[0]);
    let plain = vault.one("work:plain");
    assert_eq!((plain.todo_count, plain.todos[0].line), (1, 9));
    let done = vault.one("work:done");
    assert_eq!((done.todo_count, done.todos.len()), (0, 0));
}

#[test]
fn todos_leave_every_existing_digest_unchanged() {
    // Recorded from bob 0.10.0+168.g453140b, before requests had TODOs.
    let vault = Fixture::new();
    vault.write("work.md", TODO_BLOCK);
    let request = vault.one("work:host");
    assert_eq!(request.digest, "018624de44eb");
    assert_eq!(request.intent_digest, "5c76357d0792");
    assert_eq!(request.note_revision, "3381a0702ed30e04");
    assert_eq!(
        request.sase_block.revision.as_deref(),
        Some(
            "sha256:0945ffe5ebc68c0934da7679b1f33e26241b7ef68eea3050d0b857719664900c"
        )
    );
}

#[test]
fn video_only_note_survives_scan_and_targeted_lookup() {
    let vault = Fixture::new();
    vault.write("vid/20261220_080231.mp4", "frame");
    vault.write(
        "sase.md",
        concat!(
            "- [ ] #task Fix main deck flicker! #agent ^fix-main-deck-2\n",
            "\t- ![[vid/20261220_080231.mp4|400]]\n",
        ),
    );
    let one = vault.one("sase:fix-main-deck-2");
    assert_eq!(vault.scan(), std::slice::from_ref(&one));
    assert_eq!(
        one.snapshot.notes[0].text,
        "![[vid/20261220_080231.mp4|400]]"
    );
    assert!(one.snapshot.images.is_empty());
    let snapshot = serde_json::to_value(one.snapshot).unwrap();
    assert_eq!(
        snapshot["rows"][0]["parts"],
        json!([{"t":"embed","attachment":1}])
    );
    assert_eq!(
        snapshot["attachments"],
        json!([{
            "n":1, "kind":"video", "ext":"mp4", "path":"vid/20261220_080231.mp4",
            "status":"resolved", "size_bytes":5, "owners":["r1"],
        }])
    );
}

#[test]
fn rows_preserve_authored_structure_and_exclude_managed_subtrees() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        concat!(
        "- [ ] #task Ship #agent ^ship\n",
        "\t- ⛓️ **DEPENDS ON:** [[#^prep]]\n",
        "\t\t- managed ![[secret.png]]\n",
        "\t- 🧱 **BLOCKS:** [[#^blocked]]\n",
        "\t- 🧱 **MOVED:** [[#^from]] → [[#^to]]\n",
        "\t- 🪢 **LINKS:** [[#^related]]\n",
        "\t- 🪢 **LINKED FROM:** [[#^source]]\n",
        "\t- 🧩 **Sub-projects:** [[Child]]\n",
        "\t~~~sase\n\t![[secret.mov]]\n\t~~~\n",
        "\t- [ ] Ready [created_at:: 2026-12-14T11:15] ^ready\n",
        "\t\t- *2026-12-14 12:00 · 🤖 bob-cli-k3* — Details ^note\n",
        "\t\t\tsecond line\n",
        "\t\t\t~~~rust\n\t\t\t  x();  \n\t\t\t![[literal.png]]\n\t\t\t~~~\n",
        "\t\t- [-] Old\n\t\t\t- [ ] Skipped\n",
        "\t- **Future Work**\n",
        "\t\t- [x] Confirm\n",
        "\t\t- [ ] Try\n",
        "\t- [*] #task Next thing #bob ^next\n",
        "\t\t- not ours\n\t\t\tcontinuation\n",
        "\t\t~~~sh\n\t\t![[secret.mp4]]\n\t\t~~~\n",
        "\t- [[mail/2026/thread]]\n\t\t- mail\n",
        "\t- ⚠️ AGENT: refused · fix\n\t\t- ![[secret.mp4]]\n",
        "\t- 🛠️ **WORK LOG**\n\t\t- Done\n\t\t\thidden\n",
        "\t\t~~~sh\n\t\tlog\n\t\t~~~\n",
        "\t- Tail\n",
        "- [ ] #task Sibling ^other\n",
    ),
    );
    let request = vault.one("work:ship");
    assert!(request.flags.gmail);
    assert_eq!(request.sase_block.state, "present");
    let snapshot = serde_json::to_value(request.snapshot).unwrap();
    assert_eq!(snapshot["attachments"], json!([]));
    let rows = snapshot["rows"].as_array().unwrap();
    let tree: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r["role"].as_str().unwrap(),
                r["parent"].as_str(),
                r["depth"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        tree,
        [
            ("req", None, 1),
            ("note", Some("r1"), 2),
            ("continuation", Some("r2"), 3),
            ("code", Some("r2"), 3),
            ("req", Some("r1"), 2),
            ("req", Some("r5"), 3),
            ("drawer", None, 1),
            ("checklist", Some("r7"), 2),
            ("checklist", Some("r7"), 2),
            ("subtask", None, 1),
            ("note", None, 1),
        ],
        "{rows:#?}"
    );
    assert_eq!(rows[0]["created_at"], "2026-12-14T11:15");
    assert_eq!(rows[0]["parts"], json!([{"t":"text","text":"Ready"}]));
    assert_eq!(rows[1]["stamp"], "2026-12-14 12:00");
    assert_eq!(rows[1]["signer"], "bob-cli-k3");
    assert_eq!(rows[1]["parts"][0]["text"], "Details");
    assert_eq!(rows[2]["parts"][0]["text"], "second line");
    assert_eq!(rows[3]["info"], "rust");
    assert_eq!(rows[3]["text"], "  x();  \n![[literal.png]]");
    assert!(rows[3].get("parts").is_none());
    for (n, row) in [0, 4, 5].into_iter().enumerate() {
        let req = &snapshot["reqs"][n];
        assert_eq!(rows[row]["req_n"], req["n"]);
        assert_eq!(rows[row]["path"], req["path"]);
        assert_eq!(rows[row]["state"], req["state"]);
    }
    assert_eq!(rows[5]["state"], "excluded");
    assert_eq!(rows[6]["name"], "Future Work");
    assert_eq!(rows[7]["checked"], true);
    assert_eq!(rows[8]["checked"], false);
    assert_eq!(rows[9]["title"], "Next thing");
    assert_eq!(rows[9]["locator"], "work.md#^next");
    assert_eq!(rows[9]["lane"], "next");
    assert_eq!(rows[10]["parts"][0]["text"], "Tail");
}

#[test]
fn attachment_order_and_owners_do_not_change_legacy_snapshot_bytes() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Fix ![a](img/a%20b.png) ![[b.jpg]] #agent ^fix\n",
            "\t- [ ] Check ![[b.jpg]] ![[b.jpg]]\n",
            "\t- Detail\n",
            "\t\t- [x] ![[img/a b.png]] ![[file/doc.pdf]]\n",
        ),
    );
    vault.write("img/a b.png", "a");
    vault.write("img/b.jpg", "bb");
    vault.write("file/doc.pdf", "pdf");
    let snapshot = vault.one("work:fix").snapshot;
    // Legacy image discovery visits wikilinks before Markdown on a line.
    let legacy = serde_json::to_string(&(
        &snapshot.title,
        &snapshot.reqs,
        &snapshot.notes,
        &snapshot.images,
    ))
    .unwrap();
    assert_eq!(
        legacy,
        concat!(
            r#"["Fix ![a](img/a%20b.png) ![[b.jpg]]","#,
            r#"[{"n":1,"path":"1","depth":1,"state":"pending","text":"Check ![[b.jpg]] ![[b.jpg]]"}],"#,
            r#"[{"stamp":null,"signer":null,"depth":1,"text":"Detail"}],"#,
            r#"["img/b.jpg","img/a b.png"]]"#,
        )
    );
    let value = serde_json::to_value(snapshot).unwrap();
    assert_eq!(
        value["attachments"],
        json!([
            {"n":1,"kind":"image","ext":"png","status":"resolved","path":"img/a b.png",
             "size_bytes":1,"owners":["title","r3"]},
            {"n":2,"kind":"image","ext":"jpg","status":"resolved","path":"img/b.jpg",
             "size_bytes":2,"owners":["title","r1"]},
            {"n":3,"kind":"pdf","ext":"pdf","status":"resolved","path":"file/doc.pdf",
             "size_bytes":3,"owners":["r3"]},
        ])
    );
    assert_eq!(
        value["title_parts"],
        json!([
            {"t":"text","text":"Fix "}, {"t":"embed","attachment":1},
            {"t":"text","text":" "}, {"t":"embed","attachment":2},
        ])
    );
    assert_eq!(value["rows"][2]["parts"][0]["attachment"], 1);
}

#[test]
fn attachments_distinguish_clips_withheld_embeds_and_resolution_failures() {
    let vault = Fixture::new();
    vault.write("work.md", concat!(
        "- [ ] #task Media #agent ^media\n",
        "  - [[file/clip-20261220]] [[clip-20261220.md]] [text](file/a.txt) [[file/document.pdf]]\n",
        "  - ![[Recording.M4A]] ![[book#Page]] ![x](https://example.org/a.jpg?q=1)\n",
        "  - ![[missing.mp4]] ![[same.png]] ![[large.mkv]] ![[data.zip]] ![[a.txt]]\n",
    ));
    for path in [
        "file/clip-20261220.md",
        "file/a.txt",
        "file/document.pdf",
        "audio/Recording.M4A",
        "book.md",
        "a/same.png",
        "b/same.png",
        "data.zip",
        "a.txt",
    ] {
        vault.write(path, "sample");
    }
    fs::File::create(vault.dir.path().join("vault/large.mkv"))
        .unwrap()
        .set_len(MAX_REQUEST_ATTACHMENT_BYTES + 1)
        .unwrap();
    let snapshot =
        serde_json::to_value(vault.one("work:media").snapshot).unwrap();
    let entries = snapshot["attachments"].as_array().unwrap();
    let kinds: Vec<_> = entries
        .iter()
        .map(|a| (a["kind"].as_str().unwrap(), a["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("text", "resolved"),
            ("text", "resolved"),
            ("pdf", "resolved"),
            ("audio", "resolved"),
            ("transclusion", "unsupported"),
            ("remote", "remote"),
            ("video", "missing"),
            ("image", "ambiguous"),
            ("video", "too_large"),
            ("file", "unsupported"),
            ("file", "unsupported"),
        ],
        "{entries:#?}"
    );
    assert_eq!(entries[0]["path"], "file/clip-20261220.md");
    assert_eq!(entries[3]["ext"], "m4a");
    assert_eq!(entries[5]["ext"], "jpg");
    assert_eq!(entries[8]["size_bytes"], MAX_REQUEST_ATTACHMENT_BYTES + 1);
    for i in [5, 6, 7] {
        assert!(entries[i].get("path").is_none());
    }
    assert_eq!(snapshot["rows"][0]["parts"][2]["attachment"], 1);
}

#[test]
fn inline_parts_resolve_task_facts_and_separate_metadata_and_urls() {
    let vault = Fixture::new();
    vault.write("work.md", concat!(
        "- [ ] #task Create [[sase_podcasts]] project! #agent_plan #docs/example #awaiting_reply ",
        "(type:: dev) [priority:: high] [created:: 2026-12-01] (scheduled:: 2026-12-22) ",
        "[start:: 2026-12-02] [due:: 2026-12-24] #prj_is_blocked [fresh:: 2026-12-20] ",
        "[keeps:: 3] [[agents/2026/bound|🤖 bound]] ^ship\n",
        "  - [[other#^check|Alias]] [heading](sase_podcasts.md#Plan) [[#^ship]]\n",
        "  - [[absent]] [[dup]] [[mail/2026/thread]]\n",
        "  - [write](mailto:test@example.org) <https://example.org/page> https://example.org/path.\n",
        "  - `![[ignored.png]] [[no]] #tag` #drop [[agents/2026/bound]] (type:: ignore) ^id\n",
    ));
    vault.write("sase_podcasts.md", "# Plan\n");
    vault.write(
        "projects/other.md",
        concat!(
            "---\nparent: \"[[area]]\"\n---\n",
            "- [/] #task Verify [[agents/2026/k3|🤖 k3]] ^check\n",
        ),
    );
    vault.write("area.md", "");
    vault.write("mail/2026/thread.md", "");
    vault.write("a/dup.md", "");
    vault.write("b/dup.md", "");
    let snapshot =
        serde_json::to_value(vault.one("work:ship").snapshot).unwrap();
    assert_eq!(
        snapshot["metadata"],
        json!({
            "type":"dev","priority":"high","created":"2026-12-01","scheduled":"2026-12-22",
            "start":"2026-12-02","due":"2026-12-24","tags":["#docs/example"]
        })
    );
    assert_eq!(
        snapshot["title_parts"],
        json!([
            {"t":"text","text":"Create "},
            {"t":"link","display":"sase_podcasts","target":{
                "kind":"note","path":"sase_podcasts.md","stem":"sase_podcasts",
                "chain_stems":["sase_podcasts"],"agent_stems":[],"mail":false
            }},
            {"t":"text","text":" project!"}
        ])
    );
    let rows = &snapshot["rows"];
    let parts = &rows[0]["parts"];
    assert_eq!(
        parts[0],
        json!({"t":"link","display":"Alias","target":{
            "kind":"task","path":"projects/other.md","stem":"other","fragment_kind":"block",
            "locator":"projects/other.md#^check","title":"Verify","lane":"in_progress",
            "chain_stems":["other","area"],"agent_stems":["k3"],"mail":false,
        }})
    );
    assert_eq!(parts[2]["display"], "heading");
    assert_eq!(parts[2]["target"]["fragment_kind"], "heading");
    assert_eq!(parts[4]["target"]["locator"], "work.md#^ship");
    assert_eq!(rows[1]["parts"][0]["target"]["kind"], "missing");
    assert_eq!(rows[1]["parts"][2]["target"]["kind"], "ambiguous");
    assert_eq!(rows[1]["parts"][4]["target"]["mail"], true);
    let urls = &rows[2]["parts"];
    assert_eq!(
        urls[0],
        json!({"t":"url","display":"write","url":"mailto:test@example.org"})
    );
    assert_eq!(urls[2]["url"], "https://example.org/page");
    assert_eq!(urls[4]["url"], "https://example.org/path");
    assert_eq!(urls[5]["text"], ".");
    assert_eq!(
        rows[3]["parts"],
        json!([{"t":"text","text":"`![[ignored.png]] [[no]] #tag`"}])
    );
    assert_eq!(snapshot["attachments"], json!([]));
}

#[test]
fn closed_owners_keep_retired_scope_and_nested_recipe_examples() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        concat!(
            "- [x] #task Done ^done\r\n",
            "  - [ ] Met\r\n",
            "    ~~~sase\r\n",
            "    literal\r\n",
            "    ![[example.mp4]]\r\n",
            "    ~~~\r\n",
            "  - [>] [[#^elsewhere|Moved]]\r\n",
            "- [-] #task Cancelled ^cancelled\r\n",
            "  - [ ] Moot\r\n",
        ),
    );
    let done = vault.one("work:done");
    assert_eq!(done.sase_block.state, "absent");
    let snapshot = serde_json::to_value(done.snapshot).unwrap();
    assert_eq!(snapshot["attachments"], json!([]));
    let rows = &snapshot["rows"];
    assert_eq!(rows[0]["state"], "met");
    assert_eq!(rows[1]["role"], "code");
    assert_eq!(rows[1]["info"], "sase");
    assert_eq!(rows[1]["text"], "literal\r\n![[example.mp4]]");
    assert_eq!(rows[2]["state"], "carried");
    let cancelled =
        serde_json::to_value(vault.one("work:cancelled").snapshot).unwrap();
    assert_eq!(cancelled["rows"][0]["state"], "moot");
}

#[test]
fn relations_follow_owned_managed_lines_and_resolve_like_inline_links() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Ship #agent ^ship\n",
            "  - ⛓️ **DEPENDS ON:** [[other#^prep|Prepare]] • [[#^local]]\n",
            "  - 🧱 **BLOCKS:** [[absent#^x]]\n",
            "  - 🧱 **MOVED:** [[#^local]] → [[#^ship]]\n",
            "  - 🪢 **LINKS:** follow-up of [[dup#^x]] • [[mail/thread#^id]]\n",
            "  - 🪢 **LINKED FROM:** [[#^local]] (💬 mentions)\n",
            "  - 🧩 **Sub-projects:** [[Child]]\n",
            "  - [[other#^prep|Prepare]]\n",
            "  - [ ] #task Nested ^nested\n",
            "    - 🪢 **LINKS:** [[#^ship]]\n",
            "- [x] #task Closed ^local\n",
        ),
    );
    vault.write(
        "projects/other.md",
        concat!(
            "---\nparent: \"[[area]]\"\n---\n",
            "- [*] #task Setup [[agents/2026/k3|🤖 k3]] ^prep\n",
        ),
    );
    vault.write("area.md", "");
    vault.write("mail/thread.md", "Message ^id\n");
    vault.write("a/dup.md", "");
    vault.write("b/dup.md", "");
    let request = vault.one("work:ship");
    assert_eq!(vault.scan(), std::slice::from_ref(&request));
    let snapshot = serde_json::to_value(request.snapshot).unwrap();
    let relations = snapshot["relations"].as_array().unwrap();
    let kinds: Vec<_> = relations
        .iter()
        .map(|r| (r["kind"].as_str().unwrap(), r["origin"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("depends-on", "authored"),
            ("blocks", "generated"),
            ("links", "authored"),
            ("linked-from", "generated"),
        ]
    );
    let targets = &relations[0]["targets"];
    assert_eq!(
        targets[0],
        json!({
            "display": "Prepare", "kind": "task", "path": "projects/other.md",
            "stem":"other", "fragment_kind":"block", "locator":"projects/other.md#^prep",
            "title":"Setup", "lane":"next", "chain_stems":["other", "area"],
            "agent_stems":["k3"], "mail":false,
        })
    );
    assert_eq!(targets[1]["locator"], "work.md#^local");
    assert_eq!(targets[1]["lane"], "done");
    assert_eq!(relations[1]["targets"][0]["kind"], "missing");
    assert_eq!(relations[1]["targets"][0]["display"], "absent");
    assert_eq!(relations[2]["targets"][0]["kind"], "ambiguous");
    assert_eq!(relations[2]["targets"][1]["mail"], true);
    assert_eq!(relations[2]["targets"][1]["kind"], "note");
    let mut mentioned = targets[1].clone();
    mentioned["mention"] = json!(true);
    assert_eq!(relations[3]["targets"], json!([mentioned]));
    assert_eq!(snapshot["attachments"], json!([]));
}

#[test]
fn attachment_export_uses_part_order_and_preserves_the_image_index() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use sha2::{Digest, Sha256};

    let vault = Fixture::writer();
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Fix ![a](img/a%20b.png) ![[b.jpg]] #agent ^fix\n",
            "  - [ ] ![[vid/demo.mp4|400]] ![[b.jpg]]\n",
            "  - Listen\n",
            "    - [x] ![[sound.M4A]] [[file/report.pdf]]\n",
            "  - [[file/clip-20261220]] [[clip-20261220.md]]\n",
            "    ![movie](vid/demo.mp4)\n",
            "- [ ] #task Sibling ![[secret.png]] ^other\n",
        ),
    );
    let files = [
        ("img/a b.png", "image", "png", "first"),
        ("img/b.jpg", "image", "jpg", "second"),
        ("vid/demo.mp4", "video", "mp4", "video"),
        ("music/sound.M4A", "audio", "m4a", "audio"),
        ("file/report.pdf", "pdf", "pdf", "pdf"),
        ("file/clip-20261220.md", "text", "md", "clip"),
    ];
    for (file, _, _, bytes) in files {
        vault.write(file, bytes);
    }
    let root = vault.dir.path().join("vault");
    let request = vault.one("work:fix");
    for (i, (_, kind, ext, bytes)) in files.iter().enumerate() {
        let index = i + 1;
        let (found, _, payload) = ExportKind::Attachment
            .read(
                &root,
                "agents",
                &WaitRule::default(),
                "work:fix",
                &request.digest,
                index,
            )
            .unwrap();
        assert_eq!(found, request);
        assert_eq!(payload.index, index);
        assert_eq!(payload.note, "work.md");
        assert_eq!(payload.kind, Some(*kind));
        assert_eq!(payload.ext.as_deref(), Some(*ext));
        assert_eq!(payload.size, bytes.len() as u64);
        assert_eq!(
            payload.sha256,
            hex::encode(Sha256::digest(bytes.as_bytes()))
        );
        assert_eq!(payload.base64, STANDARD.encode(bytes.as_bytes()));
        let positions: Vec<_> = payload
            .positions
            .iter()
            .map(|p| (p.owner_kind, p.owner_position, p.embed_position, p.line))
            .collect();
        let expected = match index {
            1 => vec![("title", 1, 1, 1)],
            2 => vec![("title", 1, 2, 1), ("requirement", 1, 2, 2)],
            3 => vec![("requirement", 1, 1, 2), ("continuation", 1, 1, 6)],
            4 => vec![("checklist", 1, 1, 4)],
            5 => vec![("checklist", 1, 2, 4)],
            6 => vec![("note", 2, 1, 5), ("note", 2, 2, 5)],
            _ => unreachable!(),
        };
        assert_eq!(positions, expected, "attachment {index}");
    }
    // Legacy wiki-first order and image-only positions stay byte-compatible.
    let (_, _, image) = ExportKind::Image
        .read(
            &root,
            "agents",
            &WaitRule::default(),
            "work:fix",
            &request.digest,
            1,
        )
        .unwrap();
    assert_eq!(
        serde_json::to_value(&image).unwrap(),
        json!({
            "index":1, "note":"work.md", "size":6,
            "sha256":hex::encode(Sha256::digest(b"second")), "base64":"c2Vjb25k",
            "positions":[
                {"owner_kind":"title","owner_position":1,"embed_position":1,"line":1},
                {"owner_kind":"requirement","owner_position":1,"embed_position":1,"line":2}
            ],
        })
    );
}

#[test]
fn attachment_export_refuses_invalid_indexes_unsafe_paths_and_nonlocal_media() {
    let vault = Fixture::writer();
    let root = vault.dir.path().join("vault");
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Media #agent ^media\n",
            "  - ![[missing.mp4]] ![[same.mov]] ![[big.mkv]]\n",
            "  - ![[data.zip]] ![[book]] ![x](https://example.org/a.jpg)\n",
            "  - ![[../outside.mp4]] ![[/absolute.mp4]] ![[.hidden.mp4]]\n",
            "  - ![x](%2e%2e/other.mp4) ![x](%2Fother.mp4) ![x](%2eother.mp4)\n",
            "  - ![x](_templates/demo.mp4) ![[dir/demo.mp4]]\n",
            "  - ![[file/clip.txt]] [[.%2Ffile/clip.txt]]\n",
        ),
    );
    for path in [
        "a/same.mov",
        "b/same.mov",
        "data.zip",
        "book.md",
        ".hidden.mp4",
        "absolute.mp4",
        "other.mp4",
        ".other.mp4",
        "_templates/demo.mp4",
        "file/clip.txt",
    ] {
        vault.write(path, "secret");
    }
    fs::create_dir_all(root.join("dir/demo.mp4")).unwrap();
    fs::File::create(root.join("big.mkv"))
        .unwrap()
        .set_len(MAX_REQUEST_ATTACHMENT_BYTES + 1)
        .unwrap();
    let request = vault.one("work:media");
    let refuse = |index, digest: &str| {
        ExportKind::Attachment
            .read(
                &root,
                "agents",
                &WaitRule::default(),
                "work:media",
                digest,
                index,
            )
            .unwrap_err()
    };
    for index in 0..=16 {
        let expected = match index {
            0 | 16 => "attachment_index_invalid",
            3 => "attachment_too_large",
            4..=6 => "attachment_unsupported",
            _ => "attachment_not_found",
        };
        let error = refuse(index, &request.digest);
        assert_eq!(error.code, expected, "attachment {index}: {error:?}");
        assert_eq!(error.exit_code, 2);
    }
    assert_eq!(refuse(1, "bad").code, "invalid_digest");
    vault.write("work.md", "- [ ] #task Changed #agent ^media\n");
    let stale = refuse(1, &request.digest);
    assert_eq!(stale.code, "digest_mismatch");
    assert_eq!(stale.exit_code, 3);
}

#[cfg(unix)]
#[test]
fn attachment_export_rejects_symlinks_outside_the_vault_or_clip_folder() {
    use std::os::unix::fs::symlink;
    let vault = Fixture::writer();
    let root = vault.dir.path().join("vault");
    vault.write(
        "work.md",
        "- [ ] #task ![[escape.mp4]] [[file/clip]] #agent ^media\n",
    );
    vault.write("private.md", "not a clip");
    fs::create_dir(root.join("file")).unwrap();
    let outside = vault.dir.path().join("outside.mp4");
    fs::write(&outside, "outside").unwrap();
    symlink(outside, root.join("escape.mp4")).unwrap();
    symlink(root.join("private.md"), root.join("file/clip.md")).unwrap();
    let request = vault.one("work:media");
    for index in [1, 2] {
        let error = ExportKind::Attachment
            .read(
                &root,
                "agents",
                &WaitRule::default(),
                "work:media",
                &request.digest,
                index,
            )
            .unwrap_err();
        assert_eq!(error.code, "attachment_not_found");
    }
}

/// What a run said stays out of the next request: an agent reads the snapshot
/// as instructions.
#[test]
fn an_agent_log_never_reaches_the_request() {
    let draft = "- [/] #task Ship the export #agent ^ship\n\
                 \t```sase @apollo\n\t#plan the next step\n\t```\n\
                 \t- A note of mine\n";
    let bare = "- [/] #task Ship the export #agent ^ship\n\t- A note of mine\n";
    let log = "\t- 🤖 **AGENT LOG**\n\
               \t\t- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]] · secret summary ![[secret.png]]\n\
               \t\t\t- **Check:** secret check\n\
               \t\t\t- **Evidence:** [secret evidence ↗](https://example.org/secret)\n\
               \t\t\t```sase @mac\n\t\t\tsecret recipe\n\t\t\t- [ ] secret step\n\t\t\t```\n";
    for (contents, state) in [(draft, "present"), (bare, "absent")] {
        let vault = Fixture::new();
        vault.write("work.md", contents);
        let before = vault.one("work:ship");
        vault.write("work.md", &format!("{contents}{log}"));
        let after = vault.one("work:ship");
        assert_eq!(after.sase_block.state, state);
        assert_eq!(after.eligible, before.eligible);
        assert_eq!(after.blocked_reason, before.blocked_reason);
        let [before, after] = [before, after].map(|request| {
            let mut request = serde_json::to_value(&request).unwrap();
            // These name the note's bytes, which did change.
            for key in ["digest", "intent_digest", "note_revision"] {
                request.as_object_mut().unwrap().remove(key);
            }
            request
        });
        assert!(!after.to_string().contains("secret"), "{after:#}");
        assert_eq!(after, before);
    }
}
