//! `bob agents bind` claim-mode planner tests over fixture vaults: the
//! claimed note and its plugins-off line, exact retry, adoption by a later
//! manual bind (one note, one pickup), healing a crash between the two
//! writes, and the `request_conflict` and `invalid_value` refusals.

use std::{ffi::OsStr, fs, path::PathBuf};

use chrono::NaiveDateTime;

use super::{
    bind::{plan_bind, BindInput, BindPlan, ClaimInput},
    bind_cli::install,
    model::{AgentSize, AgentState, AgentVisibility},
    note::parse_note,
    store::{clock_at, AgentsError, AgentsVault},
};
use crate::native::{env::TestEnvGuard, note_tasks};

const REQUEST: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";
const OTHER_REQUEST: &str = "0b9e8d7c-6a5f-4e3d-9c2b-1a0f9e8d7c6b";
const BEAD: &str = "sase-k3";
const NOTE: &str = "agents/2026/sase-k3.md";

const WORK: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [ ] #task Fix images from Google Keep! #agent ^gkeep-images
  - The image should be rendered (like `%c` does) and `Z` should work on that line!
- [ ] #task Untouched neighbor ^neighbor
";

/// The plugins-off Markdown of a claimed line: the link, the raised lane,
/// and one pickup without a host.
const CLAIMED: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [/] #task Fix images from Google Keep! [[agents/2026/sase-k3|🤖 sase-k3]] ^gkeep-images
  - The image should be rendered (like `%c` does) and `Z` should work on that line!
  - 🛠️ **WORK LOG**
    - *2026-12-14 18:33* — 🤖 sase-k3 picked up
- [ ] #task Untouched neighbor ^neighbor
";

/// The claimed agent note: the v1 snapshot plus the sparse dispatch keys a
/// claim fills, with no host and no launch instant yet. `{SINCE}` is the
/// bind instant in the host's zone.
const CLAIMED_TEMPLATE: &str = "---
parent: \"[[work]]\"
agent: sase-k3
run: \"6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f\"
task: \"[[work#^gkeep-images]]\"
project: Bob CLI
mode: direct
origin: dispatch
state: claimed
state_since: \"{SINCE}\"
model:
host:
launched_at:
ended_at:
outcome:
summary:
verify:
evidence: 0
content: agent-authored
request: \"6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f\"
dispatch_host: {HOST}
bead: sase-k3
recipe: none
---
<!-- bob:agent:begin v1 -->
> [!info] ◌ Claimed · since 2026-12-14 18:33

**Timeline**

- *2026-12-14 18:33* — claimed · picked up
<!-- bob:agent:end -->

## Notes
";

fn now() -> NaiveDateTime {
    NaiveDateTime::parse_from_str("2026-12-14 18:33", "%Y-%m-%d %H:%M")
        .expect("minute")
}

fn claimed_note() -> String {
    CLAIMED_TEMPLATE
        .replace("{SINCE}", &clock_at(now()).instant)
        .replace("{HOST}", &crate::native::vault_sync::hostname_slug())
}

struct Fixture {
    dir: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp vault");
        fs::create_dir_all(dir.path().join("vault")).expect("vault dir");
        let cache = dir.path().join("cache");
        // No config file: instants use the pinned process zone (UTC).
        let config = dir.path().join("config.yml");
        let env = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache.as_os_str())),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_NO_CACHE", None),
            ("BOB_NOW", Some(OsStr::new("2026-12-14 18:33"))),
            ("TZ", Some(OsStr::new("UTC"))),
        ]);
        let fixture = Self { dir, _env: env };
        fixture.write("work.md", WORK);
        fixture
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

    fn exists(&self, relative: &str) -> bool {
        self.root().join(relative).exists()
    }

    fn plan(&self, input: &BindInput) -> Result<BindPlan, AgentsError> {
        let root = self.root();
        let settings = note_tasks::read_settings(&root);
        let vault = AgentsVault::with_folder(root, "agents".to_owned());
        plan_bind(&vault, &settings, input, now())
    }

    fn bind(&self, input: &BindInput) -> BindPlan {
        let plan = self.plan(input).expect("plan bind");
        install(&plan).expect("install bind");
        plan
    }

    fn notes(&self) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(self.root().join("agents/2026"))
                .expect("agents dir")
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with('.'))
                .collect();
        names.sort();
        names
    }
}

fn claim(request: &str, bead: &str) -> BindInput {
    BindInput {
        locator: "work:gkeep-images".to_owned(),
        agent: BEAD.to_owned(),
        project: Some("Bob CLI".to_owned()),
        mode: Some(super::model::AgentMode::Direct),
        claim: Some(ClaimInput {
            request: request.to_owned(),
            bead: bead.to_owned(),
        }),
        ..BindInput::default()
    }
}

fn manual(run: &str) -> BindInput {
    BindInput {
        locator: "work:gkeep-images".to_owned(),
        agent: BEAD.to_owned(),
        run: Some(run.to_owned()),
        host: Some("apollo".to_owned()),
        ..BindInput::default()
    }
}

#[test]
fn a_claim_writes_the_claimed_note_and_the_plugins_off_line() {
    let vault = Fixture::new();
    let plan = vault.bind(&claim(REQUEST, BEAD));
    assert_eq!(vault.read("work.md"), CLAIMED);
    assert_eq!(vault.read(NOTE), claimed_note());
    let report = &plan.report;
    assert!(report.changed && report.claimed && report.note_created);
    assert!(!report.adopted);
    assert_eq!(report.run, REQUEST);
    assert_eq!(report.host, None);
    assert_eq!(report.lane, "in_progress");
    assert_eq!(report.consumed_tags, vec!["#agent"]);
    assert_eq!(
        report.work_log.as_deref(),
        Some("*2026-12-14 18:33* — 🤖 sase-k3 picked up")
    );
    let facts = parse_note(&vault.read(NOTE)).expect("parse").note.facts;
    assert_eq!(facts.state, AgentState::Claimed);
    assert_eq!(facts.request.as_deref(), Some(REQUEST));
    assert_eq!(facts.bead.as_deref(), Some(BEAD));
    assert_eq!(facts.launched_at, None);
}

#[test]
fn a_claim_never_records_a_host_even_when_one_is_passed() {
    let vault = Fixture::new();
    let mut input = claim(REQUEST, BEAD);
    input.host = Some("athena".to_owned());
    vault.bind(&input);
    assert_eq!(vault.read("work.md"), CLAIMED);
    assert_eq!(vault.read(NOTE), claimed_note());
}

#[test]
fn an_exact_claim_retry_is_a_byte_identical_no_op() {
    let vault = Fixture::new();
    vault.bind(&claim(REQUEST, BEAD));
    for locator in ["work:gkeep-images", "work.md#^gkeep-images"] {
        let mut retry = claim(REQUEST, BEAD);
        retry.locator = locator.to_owned();
        retry.run = Some(REQUEST.to_owned());
        let replay = vault.bind(&retry);
        assert!(!replay.report.changed, "{locator}");
        assert!(replay.note.is_none());
        assert!(replay.report.work_log.is_none());
        assert_eq!(replay.report.run, REQUEST);
        assert_eq!(vault.read("work.md"), CLAIMED);
        assert_eq!(vault.read(NOTE), claimed_note());
    }
    assert_eq!(vault.notes(), vec!["sase-k3.md"]);
}

#[test]
fn a_later_manual_bind_adopts_the_claim_without_a_second_pickup() {
    let vault = Fixture::new();
    vault.bind(&claim(REQUEST, BEAD));
    let adopted = vault.bind(&manual("202612141900"));
    let report = &adopted.report;
    assert!(report.adopted);
    assert!(!report.changed);
    assert!(!report.note_created);
    assert!(report.work_log.is_none());
    assert_eq!(report.stem, BEAD);
    assert_eq!(report.run, REQUEST);
    assert_eq!(vault.read("work.md"), CLAIMED);
    assert_eq!(vault.read(NOTE), claimed_note());
    assert_eq!(vault.notes(), vec!["sase-k3.md"]);

    // The same agent bound manually to another task is a different run.
    vault.write("other.md", "- [ ] #task Elsewhere ^elsewhere\n");
    let mut elsewhere = manual("202612141900");
    elsewhere.locator = "other:elsewhere".to_owned();
    let other = vault.bind(&elsewhere);
    assert!(!other.report.adopted);
    assert_eq!(other.report.stem, "sase-k3-2");
}

#[test]
fn adoption_heals_a_claim_whose_task_write_never_landed() {
    let vault = Fixture::new();
    // A crash between the two writes leaves the claimed note only.
    let plan = vault.plan(&claim(REQUEST, BEAD)).expect("plan");
    let (path, text) = plan.note.expect("new note");
    fs::create_dir_all(path.parent().expect("year folder")).expect("mkdir");
    fs::write(path, text).expect("orphan note");
    assert_eq!(vault.read("work.md"), WORK);

    let adopted = vault.bind(&manual("202612141900"));
    assert!(adopted.report.adopted);
    assert!(adopted.report.changed);
    assert!(!adopted.report.note_created);
    assert_eq!(
        vault.read("work.md"),
        CLAIMED.replace(
            "🤖 sase-k3 picked up\n",
            "🤖 sase-k3 picked up on apollo\n"
        )
    );
    assert_eq!(vault.read(NOTE), claimed_note());
    assert_eq!(vault.notes(), vec!["sase-k3.md"]);
}

#[test]
fn a_claim_retry_after_a_crash_converges_on_one_note_and_one_link() {
    let vault = Fixture::new();
    let plan = vault.plan(&claim(REQUEST, BEAD)).expect("plan");
    let (path, text) = plan.note.expect("new note");
    fs::create_dir_all(path.parent().expect("year folder")).expect("mkdir");
    fs::write(path, text).expect("orphan note");

    let retry = vault.bind(&claim(REQUEST, BEAD));
    assert!(retry.report.changed);
    assert!(!retry.report.note_created);
    assert!(!retry.report.adopted);
    assert_eq!(vault.read("work.md"), CLAIMED);
    assert_eq!(vault.read(NOTE), claimed_note());
    assert_eq!(vault.notes(), vec!["sase-k3.md"]);
}

#[test]
fn another_request_for_the_same_task_and_agent_conflicts() {
    let vault = Fixture::new();
    vault.bind(&claim(REQUEST, BEAD));
    let error = vault
        .plan(&claim(OTHER_REQUEST, BEAD))
        .expect_err("other request");
    assert_eq!((error.code, error.exit_code), ("request_conflict", 2));
    assert!(error.message.contains(REQUEST), "{}", error.message);

    // The same request drafted as another bead conflicts too.
    let error = vault
        .plan(&claim(REQUEST, "sase-k4"))
        .expect_err("other bead");
    assert_eq!((error.code, error.exit_code), ("request_conflict", 2));
    assert_eq!(vault.read("work.md"), CLAIMED);
    assert_eq!(vault.notes(), vec!["sase-k3.md"]);
}

#[test]
fn claim_ids_must_be_present_and_the_run_must_be_the_request() {
    let vault = Fixture::new();
    for (request, bead) in [(" ", BEAD), (REQUEST, "")] {
        let error = vault
            .plan(&claim(request, bead))
            .expect_err("empty claim id");
        assert_eq!((error.code, error.exit_code), ("invalid_value", 2));
    }
    let mut input = claim(REQUEST, BEAD);
    input.run = Some("202612141900".to_owned());
    let error = vault.plan(&input).expect_err("run differs");
    assert_eq!((error.code, error.exit_code), ("invalid_value", 2));
    assert!(error.message.contains("--request"), "{}", error.message);
    assert_eq!(vault.read("work.md"), WORK);
    assert!(!vault.exists("agents"));
}

const NEXT: &str = "sase-k4";
const NEXT_NOTE: &str = "agents/2026/sase-k4.md";

fn claim_generation(agent: &str, request: &str, bead: &str) -> BindInput {
    BindInput {
        locator: "work:gkeep-images".to_owned(),
        agent: agent.to_owned(),
        project: Some("Bob CLI".to_owned()),
        mode: Some(super::model::AgentMode::Direct),
        claim: Some(ClaimInput {
            request: request.to_owned(),
            bead: bead.to_owned(),
        }),
        ..BindInput::default()
    }
}

#[test]
fn supersedes_swaps_the_one_agent_link_and_sets_next_on_the_prior() {
    let vault = Fixture::new();
    vault.bind(&claim(REQUEST, BEAD));
    let mut next = claim_generation(NEXT, OTHER_REQUEST, NEXT);
    next.supersedes = Some(BEAD.to_owned());
    next.size = Some(AgentSize::Small);
    next.visibility = Some(AgentVisibility::Private);
    let plan = vault.bind(&next);
    assert!(plan.report.changed);
    assert_eq!(plan.report.replaced, vec![BEAD]);
    assert_eq!(plan.report.stem, NEXT);
    let work = vault.read("work.md");
    assert!(
        work.contains("[[agents/2026/sase-k4|🤖 sase-k4]]"),
        "{work}"
    );
    assert!(
        !work.contains("[[agents/2026/sase-k3|🤖 sase-k3]]"),
        "{work}"
    );
    assert_eq!(
        work.matches("[[agents/").count(),
        1,
        "exactly one agent link left: {work}"
    );
    assert!(
        work.contains("🤖 sase-k4 picked up (after sase-k3)"),
        "{work}"
    );
    let prior = vault.read(NOTE);
    assert!(prior.contains("next: sase-k4"), "{prior}");
    assert!(prior.contains("state: claimed"), "{prior}");
    let fresh = parse_note(&vault.read(NEXT_NOTE)).expect("next note");
    assert_eq!(fresh.note.facts.state, AgentState::Claimed);
    assert_eq!(fresh.note.facts.size.as_deref(), Some("small"));
    assert_eq!(fresh.note.facts.visibility.as_deref(), Some("private"));
    assert_eq!(fresh.note.facts.request.as_deref(), Some(OTHER_REQUEST));

    let replay = vault.bind(&next);
    assert!(!replay.report.changed);
    assert_eq!(vault.read("work.md"), work);
    assert_eq!(vault.read(NOTE), prior);
    assert_eq!(vault.notes(), vec!["sase-k3.md", "sase-k4.md"]);
}

#[test]
fn claim_and_supersede_preserve_task_sase_blocks() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [ ] #task Fix images from Google Keep! #agent ^gkeep-images\n",
            "  ```sase\n",
            "  #plan --dry\n",
            "echo unindented recipe line\n",
            "  ```\n",
        ),
    );
    let plan = vault.bind(&claim(REQUEST, BEAD));
    assert!(plan.report.changed);
    let mut next = claim_generation(NEXT, OTHER_REQUEST, NEXT);
    next.supersedes = Some(BEAD.to_owned());
    let superseded = vault.bind(&next);
    assert!(superseded.report.changed);
    let work = vault.read("work.md");
    assert!(
        work.contains(
            "  ```sase\n  #plan --dry\necho unindented recipe line\n  ```"
        ),
        "{work}"
    );
    assert!(
        work.contains("[[agents/2026/sase-k4|🤖 sase-k4]]"),
        "{work}"
    );
}
