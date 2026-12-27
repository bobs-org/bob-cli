//! `bob agents bind` planner tests over fixture vaults: the line-borne
//! link, tag consumption, block-ID minting, the lane raise, the stamped
//! Work Log, idempotent replay, the `--expect` guard, refusals, stem
//! suffixes, link replacement, authored-byte preservation, and derived
//! titles that never read the robot alias.

use std::{collections::HashSet, ffi::OsStr, fs, path::PathBuf};

use chrono::NaiveDateTime;

use super::waits::WaitRule;
use super::{
    bind::{agent_name, plan_bind, BindInput, BindPlan, EXIT_STALE_DIGEST},
    bind_cli::install,
    model::AgentMode,
    note::parse_note,
    requests::request_for_task,
    store::{AgentsError, AgentsVault},
};
use crate::native::{
    capture_block_ids, env::TestEnvGuard, note_tasks, task_status_hooks,
};

const WORK: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [ ] #task Fix images from Google Keep! #agent ^gkeep-images
  - The image should be rendered (like `%c` does) and `Z` should work on that line!
- [ ] #task Untouched neighbor ^neighbor
";

const BOUND: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [/] #task Fix images from Google Keep! [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] ^gkeep-images
  - The image should be rendered (like `%c` does) and `Z` should work on that line!
  - 🛠️ **WORK LOG**
    - *2026-12-14 18:33* — 🤖 bob-cli-k3 picked up on athena
- [ ] #task Untouched neighbor ^neighbor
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
            ("BOB_NOW", Some(OsStr::new("2026-12-14 18:33"))),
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

    fn exists(&self, relative: &str) -> bool {
        self.root().join(relative).exists()
    }

    fn vault(&self) -> AgentsVault {
        AgentsVault::with_folder(self.root(), "agents".to_owned())
    }

    fn plan(&self, input: &BindInput) -> Result<BindPlan, AgentsError> {
        let root = self.root();
        let settings = note_tasks::read_settings(&root);
        plan_bind(&self.vault(), &settings, input, now("2026-12-14 18:33"))
    }

    fn bind(&self, input: &BindInput) -> BindPlan {
        let plan = self.plan(input).expect("plan bind");
        install(&plan).expect("install bind");
        plan
    }

    fn digest(&self, locator: &str) -> String {
        request_for_task(&self.root(), "agents", &WaitRule::default(), locator)
            .expect("request")
            .0
            .digest
    }
}

fn now(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("minute")
}

fn input(locator: &str, agent: &str, run: &str) -> BindInput {
    BindInput {
        locator: locator.to_owned(),
        agent: agent.to_owned(),
        run: Some(run.to_owned()),
        host: Some("athena".to_owned()),
        model: Some("opus".to_owned()),
        project: Some("bob-cli".to_owned()),
        ..BindInput::default()
    }
}

#[test]
fn bind_writes_the_plugins_off_line_work_log_and_note() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    let plan = vault.bind(&input("work:gkeep-images", "bob-cli-k3", "r1"));
    assert_eq!(vault.read("work.md"), BOUND);
    let report = &plan.report;
    assert!(report.changed);
    assert!(report.note_created);
    assert!(report.lane_raised);
    assert_eq!(report.lane_before, "ready");
    assert_eq!(report.lane, "in_progress");
    assert_eq!(report.consumed_tags, vec!["#agent"]);
    assert_eq!(report.mode, "direct");
    assert_eq!(report.locator, "work.md#^gkeep-images");
    assert!(!report.block_id_minted);
    assert_eq!(report.note_path, "agents/2026/bob-cli-k3.md");
    assert_eq!(
        report.work_log.as_deref(),
        Some("*2026-12-14 18:33* — 🤖 bob-cli-k3 picked up on athena")
    );
    assert_ne!(report.digest, report.digest_before);
    assert_eq!(report.digest, vault.digest("work:gkeep-images"));

    let note = vault.read("agents/2026/bob-cli-k3.md");
    let facts = parse_note(&note).expect("parse note").note.facts;
    assert_eq!(facts.parent.as_deref(), Some("[[work]]"));
    assert_eq!(facts.task.as_deref(), Some("[[work#^gkeep-images]]"));
    assert_eq!(facts.state.as_str(), "running");
    assert_eq!(facts.origin.as_deref(), Some("bind"));
    assert_eq!(facts.mode.as_deref(), Some("direct"));
    assert_eq!(facts.run, "r1");
    assert_eq!(facts.host.as_deref(), Some("athena"));
    assert!(
        note.contains("- *2026-12-14 18:33* — running · picked up on athena")
    );
}

#[test]
fn replay_is_a_byte_identical_no_op() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    let request = input("work:gkeep-images", "bob-cli-k3", "r1");
    vault.bind(&request);
    let line_before = vault.read("work.md");
    let note_before = vault.read("agents/2026/bob-cli-k3.md");
    let replay = vault.bind(&request);
    assert!(!replay.report.changed);
    assert!(replay.note.is_none());
    assert!(replay.report.work_log.is_none());
    assert_eq!(vault.read("work.md"), line_before);
    assert_eq!(vault.read("agents/2026/bob-cli-k3.md"), note_before);
    assert!(!vault.exists("agents/2026/bob-cli-k3-2.md"));
}

#[test]
fn a_stale_expect_digest_exits_three_and_writes_nothing() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    let digest = vault.digest("work:gkeep-images");
    let mut request = input("work:gkeep-images", "bob-cli-k3", "r1");
    request.expect = Some("000000000000".to_owned());
    let error = vault.plan(&request).expect_err("stale digest");
    assert_eq!(error.code, "digest_mismatch");
    assert_eq!(error.exit_code, EXIT_STALE_DIGEST);
    assert_eq!(vault.read("work.md"), WORK);
    assert!(!vault.exists("agents"));

    request.expect = Some("not-a-digest".to_owned());
    let error = vault.plan(&request).expect_err("bad digest");
    assert_eq!((error.code, error.exit_code), ("invalid_value", 2));

    request.expect = Some(digest.to_uppercase());
    vault.bind(&request);
    assert_eq!(vault.read("work.md"), BOUND);
}

#[test]
fn closed_tasks_refuse_and_blocked_tasks_keep_their_checkbox() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [x] #task Done already ^done\n\
         - [-] #task Cancelled ^gone\n\
         - [?] #task Waiting on a part #agent [scheduled:: 2027-01-05] ^held\n",
    );
    for locator in ["work:done", "work:gone"] {
        let error = vault
            .plan(&input(locator, "k3", "r1"))
            .expect_err("closed task");
        assert_eq!((error.code, error.exit_code), ("task_closed", 2));
    }
    assert!(!vault.exists("agents"));
    let plan = vault.bind(&input("work:held", "k3", "r1"));
    assert!(!plan.report.lane_raised);
    assert_eq!(plan.report.lane, "blocked");
    assert_eq!(
        vault.read("work.md").lines().nth(2),
        Some(
            "- [?] #task Waiting on a part [[agents/2026/k3|🤖 k3]] \
             [scheduled:: 2027-01-05] ^held"
        )
    );
    assert!(vault
        .read("work.md")
        .contains("\t- *2026-12-14 18:33* — 🤖 k3 picked up on athena"));
}

#[test]
fn next_raises_and_in_progress_stays() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [*] #task Next one ^next\n- [/] #task Pending one ^wip\n",
    );
    let next = vault.bind(&input("work:next", "a1", "r1"));
    assert_eq!(
        (next.report.lane_before, next.report.lane),
        ("next", "in_progress")
    );
    let wip = vault.bind(&input("work:wip", "a2", "r2"));
    assert!(!wip.report.lane_raised);
    let text = vault.read("work.md");
    assert!(text
        .starts_with("- [/] #task Next one [[agents/2026/a1|🤖 a1]] ^next\n"));
    assert!(text
        .contains("- [/] #task Pending one [[agents/2026/a2|🤖 a2]] ^wip\n"));
}

#[test]
fn recurring_agent_anchor_avoids_the_archived_occurrence() {
    let vault = Fixture::new();
    vault.write("work.md", "- [ ] #task Sort the garage shelves #agent [repeat:: every month] [due:: 2026-12-20]\n");
    vault.write(
        "done/work_done.md",
        "- [x] #task Earlier ^sort-garage-shelves-20261220\n",
    );
    let key = super::requests::scan_requests(
        &vault.root(),
        "agents",
        &WaitRule::default(),
    )
    .unwrap()
    .requests[0]
        .locator
        .clone();
    let plan = vault.bind(&input(&key, "k3", "r1"));
    assert_eq!(plan.report.block_id, "sort-garage-shelves-20261220-2");
}

#[test]
fn a_task_without_a_block_id_gets_one_minted_from_its_title() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Sort the garage shelves #agent [due:: 2026-12-20]\n",
    );
    let key = super::requests::scan_requests(
        &vault.root(),
        "agents",
        &WaitRule::default(),
    )
    .expect("scan")
    .requests[0]
        .locator
        .clone();
    let plan = vault.bind(&input(&key, "k3", "r1"));
    assert!(plan.report.block_id_minted);
    assert_eq!(plan.report.block_id, "sort-garage-shelves");
    assert_eq!(plan.report.mode, "direct");
    assert_eq!(
        vault.read("work.md").lines().next(),
        Some(
            "- [/] #task Sort the garage shelves [[agents/2026/k3|🤖 k3]] \
             [due:: 2026-12-20] ^sort-garage-shelves"
        )
    );
    let facts = parse_note(&vault.read("agents/2026/k3.md"))
        .expect("note")
        .note
        .facts;
    assert_eq!(facts.task.as_deref(), Some("[[work#^sort-garage-shelves]]"));
    // Replaying with the new block locator is a no-op.
    let replay = vault.bind(&input("work:sort-garage-shelves", "k3", "r1"));
    assert!(!replay.report.changed);
}

/// A capture birth puts `created_at` left of its trailing `#agent` tag
/// (docs/task-instants.md §Rollout). Bind consumes the tag and lands the
/// link left of the companion, so the birth minute still resolves.
#[test]
fn a_capture_born_minute_stays_beside_created_after_bind() {
    use crate::native::task_instants::task_instants;
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Fix the build [created_at:: 2026-11-30T10:00] \
         #agent [created::2026-11-30] ^fix-build\n",
    );
    vault.bind(&input("work:fix-build", "k3", "r1"));
    let text = vault.read("work.md");
    let line = text.lines().next().expect("bound line");
    assert_eq!(
        line,
        "- [/] #task Fix the build [[agents/2026/k3|🤖 k3]] \
         [created_at:: 2026-11-30T10:00] [created::2026-11-30] ^fix-build"
    );
    let resolved = task_instants(line);
    assert_eq!(
        resolved.created.and_then(|created| created.minute),
        Some(now("2026-11-30 10:00"))
    );
    assert!(resolved.issues.is_empty(), "{:?}", resolved.issues);
}

#[test]
fn a_different_agent_replaces_the_link_and_the_old_note_keeps_its_history() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    vault.bind(&input("work:gkeep-images", "bob-cli-k3", "r1"));
    let old_note = vault.read("agents/2026/bob-cli-k3.md");
    let plan = vault.bind(&input("work:gkeep-images", "bob-cli-k9", "r9"));
    assert_eq!(plan.report.replaced, vec!["bob-cli-k3"]);
    assert_eq!(
        plan.report.work_log.as_deref(),
        Some(
            "*2026-12-14 18:33* — 🤖 bob-cli-k9 picked up on athena (after \
             bob-cli-k3)"
        )
    );
    let text = vault.read("work.md");
    assert!(text.contains(
        "- [/] #task Fix images from Google Keep! \
         [[agents/2026/bob-cli-k9|🤖 bob-cli-k9]] ^gkeep-images\n"
    ));
    assert!(!text.contains("agents/2026/bob-cli-k3"));
    assert_eq!(vault.read("agents/2026/bob-cli-k3.md"), old_note);
    assert!(vault
        .read("agents/2026/bob-cli-k9.md")
        .contains("running · picked up on athena (after bob-cli-k3)"));
}

#[test]
fn another_run_of_the_same_name_gets_a_numeric_suffix() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task First ^first\n- [ ] #task Second ^second\n",
    );
    vault.bind(&input("work:first", "beads-2.5", "r1"));
    let second = vault.bind(&input("work:second", "beads-2.5", "r2"));
    assert_eq!(second.report.stem, "beads-2.5-2");
    assert!(vault
        .read("work.md")
        .contains("[[agents/2026/beads-2.5-2|🤖 beads-2.5]] ^second"));
    // The same run again finds its suffixed note instead of minting -3.
    let replay = vault.bind(&input("work:second", "beads-2.5", "r2"));
    assert!(!replay.report.changed);
    assert!(!vault.exists("agents/2026/beads-2.5-3.md"));
    // One run binds one task.
    let error = vault
        .plan(&input("work:first", "beads-2.5", "r2"))
        .expect_err("run bound elsewhere");
    assert_eq!((error.code, error.exit_code), ("agent_run_bound", 2));
}

#[test]
fn authored_bytes_outside_the_edited_line_survive() {
    let vault = Fixture::new();
    let before = "---\r\nparent: \"[[home]]\"\r\n---\r\n\r\n\
         - [ ] #task Tabbed task [[ref/design|design]] #now [due:: 2026-12-20] (priority:: high) ^tabbed\r\n\
         \t- [ ] A requirement\r\n\
         \t- An authored note with #agent in prose\r\n\
         \t- 🛠️ **WORK LOG**\r\n\
         \t\t- *2026-12-01 09:00* — earlier work\r\n\
         - [ ] #task Neighbor #agent ^neighbor\r\n";
    vault.write("home.md", "# Home\n");
    vault.write("work.md", before);
    vault.bind(&input("work:tabbed", "k3", "r1"));
    let after = vault.read("work.md");
    let expected = before
        .replace(
            "- [ ] #task Tabbed task [[ref/design|design]] #now [due::",
            "- [/] #task Tabbed task [[ref/design|design]] #now \
             [[agents/2026/k3|🤖 k3]] [due::",
        )
        .replace(
            "\t- 🛠️ **WORK LOG**\r\n",
            "\t- 🛠️ **WORK LOG**\r\n\t\t- *2026-12-14 18:33* — 🤖 k3 \
             picked up on athena\r\n",
        );
    assert_eq!(after, expected);
}

#[test]
fn agent_names_become_filename_safe_stems() {
    assert_eq!(agent_name("bob-cli-k3").expect("name"), "bob-cli-k3");
    assert_eq!(
        agent_name("bbugyi200.athena.beads-2.5").expect("name"),
        "bbugyi200.athena.beads-2.5"
    );
    assert_eq!(
        agent_name(" my agent/run: 7 ").expect("name"),
        "my-agent-run-7"
    );
    assert_eq!(agent_name("[[x|y]]").expect("name"), "x-y");
    assert_eq!(agent_name("notes.md").expect("name"), "notes-md");
    let error = agent_name(" /// ").expect_err("nothing left");
    assert_eq!(error.code, "invalid_agent");
}

#[test]
fn the_mode_flag_wins_and_an_untagged_task_binds_manual() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Plain ^plain\n- [ ] #task Armed #agent ^armed\n",
    );
    let plain = vault.bind(&input("work:plain", "a1", "r1"));
    assert_eq!(plain.report.mode, "manual");
    assert!(plain.report.consumed_tags.is_empty());
    let mut planned = input("work:armed", "a2", "r2");
    planned.mode = Some(AgentMode::Plan);
    let planned = vault.bind(&planned);
    assert_eq!(planned.report.mode, "plan");
    assert_eq!(planned.report.consumed_tags, vec!["#agent"]);
}

#[test]
fn retired_tags_refuse_bind_in_either_order_and_keep_bytes() {
    let recipe = concat!(
        "- [ ] #task Mixed tags {tags} ^mix\n",
        "\t```sase\n",
        "\t#plan\n",
        "\t```\n",
    );
    for (tags, stem) in [
        ("#agent_plan", "plan"),
        ("#agent_research", "research"),
        ("#agent #agent_plan", "plan-second"),
        ("#agent_plan #agent", "plan-first"),
        ("#agent #agent_research", "research-second"),
        ("#agent_research #agent", "research-first"),
        ("#AGENT_PLAN", "plan-case"),
        ("#agent_plan #agent_research", "both"),
    ] {
        let vault = Fixture::new();
        let before = recipe.replace("{tags}", tags);
        vault.write("work.md", &before);
        let mut request = input("work:mix", "k3", "r1");
        request.mode = Some(AgentMode::Direct);
        let error = vault.plan(&request).expect_err(stem);
        assert_eq!(
            (error.code, error.exit_code),
            ("retired_agent_tag", 2),
            "{stem}"
        );
        assert!(
            error.message.contains("retired"),
            "{stem}: {}",
            error.message
        );
        if tags.to_ascii_lowercase().contains("agent_plan") {
            assert!(
                error.message.contains("#plan"),
                "{stem}: {}",
                error.message
            );
        } else {
            assert!(
                error.message.contains("#research_swarm"),
                "{stem}: {}",
                error.message
            );
        }
        assert!(
            !error.message.contains("Mixed tags"),
            "{stem}: leaked task text: {}",
            error.message
        );
        assert_eq!(vault.read("work.md"), before, "{stem}");
        assert!(!vault.exists("agents"), "{stem}");
    }
}

#[test]
fn already_linked_replay_leaves_a_retired_tag_untouched() {
    let vault = Fixture::new();
    vault.write("work.md", "- [ ] #task Mixed #agent ^mix\n");
    let request = input("work:mix", "k3", "r1");
    vault.bind(&request);
    let with_retired =
        vault.read("work.md").replace(" ^mix", " #agent_plan ^mix");
    vault.write("work.md", &with_retired);
    let replay = vault.bind(&request);
    assert!(!replay.report.changed);
    assert!(replay.report.consumed_tags.is_empty());
    assert_eq!(vault.read("work.md"), with_retired);
    assert!(vault.read("work.md").contains("#agent_plan"));
}

#[test]
fn near_miss_and_code_decoy_tags_do_not_count_as_retired() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        "- [ ] #task Near #agents #agent-plan ^near\n\
         - [ ] #task Decoy `#agent_plan` #agent ^decoy\n\
         - [ ] #task Link [x #agent_plan](https://example.com) #agent ^link\n",
    );
    let near = vault.bind(&input("work:near", "n1", "r1"));
    assert_eq!(near.report.mode, "manual");
    assert!(near.report.consumed_tags.is_empty());
    assert!(vault.read("work.md").contains("#agents"));
    assert!(vault.read("work.md").contains("#agent-plan"));

    let decoy = vault.bind(&input("work:decoy", "n2", "r2"));
    assert_eq!(decoy.report.mode, "direct");
    assert_eq!(decoy.report.consumed_tags, vec!["#agent"]);
    assert!(vault.read("work.md").contains("`#agent_plan`"));

    let linked = vault.bind(&input("work:link", "n3", "r3"));
    assert_eq!(linked.report.mode, "direct");
    assert_eq!(linked.report.consumed_tags, vec!["#agent"]);
    assert!(vault.read("work.md").contains("[x #agent_plan]"));
}

#[test]
fn derived_titles_never_read_the_robot_alias() {
    let description = "Fix images [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] \
                       [due:: 2026-12-20]";
    assert_eq!(task_status_hooks::title_for_mint(description), "Fix images");
    let used = HashSet::new();
    assert_eq!(
        capture_block_ids::mint_block_id(
            "[[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] Fix images",
            &used
        ),
        "fix-images"
    );
}

/// A childless task has no first child to copy, so the Work Log takes one
/// step of the note's own indent unit per level (two spaces for any
/// space-indented note, like the Schedule Log), never a tab in a space note
/// and never the task's whole indent again.
#[test]
fn a_childless_task_work_log_follows_the_note_indent_unit() {
    let vault = Fixture::new();
    let two_space = "\
- [ ] #task Spaced top ^top
- [ ] #task Parent ^parent
  - A note
";
    vault.write("two.md", two_space);
    vault.bind(&input("two:top", "k1", "r1"));
    assert_eq!(
        vault.read("two.md"),
        "\
- [/] #task Spaced top [[agents/2026/k1|🤖 k1]] ^top
  - 🛠️ **WORK LOG**
    - *2026-12-14 18:33* — 🤖 k1 picked up on athena
- [ ] #task Parent ^parent
  - A note
"
    );

    vault.write(
        "four.md",
        "\
- [ ] #task Parent ^parent
    - [ ] #task Nested child ^nested
        - [ ] #task Deeper child ^deeper
- [ ] #task After ^after
",
    );
    vault.bind(&input("four:deeper", "k2", "r2"));
    vault.bind(&input("four:after", "k3", "r3"));
    assert_eq!(
        vault.read("four.md"),
        "\
- [ ] #task Parent ^parent
    - [ ] #task Nested child ^nested
        - [/] #task Deeper child [[agents/2026/k2|🤖 k2]] ^deeper
          - 🛠️ **WORK LOG**
            - *2026-12-14 18:33* — 🤖 k2 picked up on athena
- [/] #task After [[agents/2026/k3|🤖 k3]] ^after
  - 🛠️ **WORK LOG**
    - *2026-12-14 18:33* — 🤖 k3 picked up on athena
"
    );

    vault.write(
        "tabs.md",
        "- [ ] #task Parent ^parent\n\t- [ ] #task Tabbed child ^child\n",
    );
    vault.bind(&input("tabs:child", "k4", "r4"));
    assert_eq!(
        vault.read("tabs.md"),
        "- [ ] #task Parent ^parent\n\
         \t- [/] #task Tabbed child [[agents/2026/k4|🤖 k4]] ^child\n\
         \t\t- 🛠️ **WORK LOG**\n\
         \t\t\t- *2026-12-14 18:33* — 🤖 k4 picked up on athena\n"
    );

    for (note, locator, agent, run) in [
        ("two.md", "two:top", "k1", "r1"),
        ("four.md", "four:deeper", "k2", "r2"),
        ("tabs.md", "tabs:child", "k4", "r4"),
    ] {
        let before = vault.read(note);
        let replay = vault.bind(&input(locator, agent, run));
        assert!(!replay.report.changed, "{locator} replay changed");
        assert_eq!(vault.read(note), before, "{locator} replay bytes");
    }
}

#[test]
fn bind_preserves_task_sase_blocks_when_consuming_agent_tag_and_minting_id() {
    let vault = Fixture::new();
    let note = concat!(
        "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
        "- [ ] #task Deploy release #agent\n",
        "  ```sase\n",
        "  - 🛠️ **WORK LOG**\n",
        "    - *2026-12-01 00:00* — decoy inside fence\n",
        "echo unindented body\n",
        "  ```\n",
    );
    vault.write("work.md", note);
    let request = super::requests::scan_requests(
        &vault.root(),
        "agents",
        &WaitRule::default(),
    )
    .expect("scan request")
    .requests
    .into_iter()
    .next()
    .expect("one request");
    let plan = vault.bind(&input(&request.locator, "bob-cli-k3", "r1"));
    assert!(plan.report.changed);
    let updated = vault.read("work.md");
    assert!(
        updated.contains(concat!(
            "  ```sase\n",
            "  - 🛠️ **WORK LOG**\n",
            "    - *2026-12-01 00:00* — decoy inside fence\n",
            "echo unindented body\n",
            "  ```\n",
            "  - 🛠️ **WORK LOG**\n",
            "    - *2026-12-14 18:33* — 🤖 bob-cli-k3 picked up on athena\n",
        )),
        "{updated}"
    );
}
