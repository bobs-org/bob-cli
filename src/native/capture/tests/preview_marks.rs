//! Preview marks on `pomodoro_blocks`, `task_blocks`, `preview_rows`,
//! item-level `task_line` fallbacks, and card/offer/project-link rows.

use super::{
    sase_blocks::{make_request, TASKS_PLUGIN_DATA_JSON},
    *,
};
use crate::native::env::TestEnvGuard;
use serde_json::Value;
use std::ffi::OsStr;

const CONFIG: &str = concat!(
    "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
    "agents:\n  folder: agents\n  writer: apollo\n  machines:\n",
    "    - name: apollo\n      label: workstation\n      color: orange\n",
    "    - name: athena\n      label: home server\n      color: blue\n",
    "themes:\n  BUILD: yellow\n  WORK: blue\n  MEET: green\n",
);

const AREA: &str = "---\ntype: \"[[area]]\"\n---\n## Tasks\n";

const RUNNING_AGENT_A1: &str = concat!(
    "---\n",
    "agent: \"a1\"\n",
    "run: \"run-1\"\n",
    "origin: \"dispatch\"\n",
    "dispatch_host: \"apollo\"\n",
    "state: \"running\"\n",
    "state_since: \"2026-12-22T09:50:00+00:00\"\n",
    "observed_at: \"2026-12-22T09:55:00+00:00\"\n",
    "evidence: 0\n",
    "---\n",
);

const REVIEW_AGENT_A2: &str = concat!(
    "---\n",
    "agent: \"a2\"\n",
    "run: \"run-2\"\n",
    "origin: \"dispatch\"\n",
    "dispatch_host: \"athena\"\n",
    "state: \"review\"\n",
    "state_since: \"2026-12-22T09:40:00+00:00\"\n",
    "evidence: 1\n",
    "---\n",
);

struct Fixture {
    vault: PathBuf,
    _env: TestEnvGuard,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new(day_contents: &str, notes: &[(&str, &str)]) -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            fs::write(path, text).expect("write");
        };
        let plugin = ".obsidian/plugins/obsidian-tasks-plugin/data.json";
        write(vault.join(plugin), TASKS_PLUGIN_DATA_JSON);
        let day = vault.join("2026/20261222.md");
        write(day.clone(), day_contents);
        for (note, text) in notes {
            write(vault.join(note), text);
        }
        let config = temp.path().join("config.yml");
        write(config.clone(), CONFIG);
        let state = temp.path().join("state");
        let env = TestEnvGuard::set(&[
            ("XDG_STATE_HOME", Some(state.as_os_str())),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_DAY_FILE", Some(day.as_os_str())),
            ("BOB_NOW", Some(OsStr::new("2026-12-22 10:00:00"))),
            ("TZ", Some(OsStr::new("UTC0"))),
            ("BOB_TEST_AGENT_NAME", None),
            ("HOSTNAME", Some(OsStr::new("apollo"))),
        ]);
        Self {
            vault,
            _env: env,
            _temp: temp,
        }
    }

    fn request(&self, draft: &str, dry_run: bool) -> CaptureRequest {
        make_request(&self.vault, draft, dry_run)
    }

    fn run(&self, draft: &str, dry_run: bool) -> Value {
        let result = capture_with_sase_blocks(self.request(draft, dry_run))
            .unwrap_or_else(|error| panic!("{draft}: {error:?}"));
        serde_json::to_value(result).expect("capture JSON")
    }

    fn run_req(&self, req: CaptureRequest) -> Result<Value, CaptureError> {
        capture_with_sase_blocks(req)
            .map(|result| serde_json::to_value(result).expect("capture JSON"))
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault.join(note)).expect("read note")
    }
}

fn mark_kinds(row: &Value) -> Vec<&str> {
    row["marks"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|mark| mark["kind"].as_str())
                .collect()
        })
        .unwrap_or_default()
}

fn mark_by_kind<'a>(row: &'a Value, kind: &str) -> Option<&'a Value> {
    row["marks"]
        .as_array()?
        .iter()
        .find(|mark| mark["kind"].as_str() == Some(kind))
}

fn slice_link_range(row: &Value) -> Option<&str> {
    let text = row["text"].as_str()?;
    let range = row["link_range"].as_array()?;
    let start = range.first()?.as_u64()? as usize;
    let end = range.get(1)?.as_u64()? as usize;
    text.get(start..end)
}

#[test]
fn pomodoro_blocks_dedicated_links_ranges_events_offclock_and_skips() {
    let day = concat!(
        "## Events\n",
        "- [/] #task **1830-1900** Standup [[agents/2026/a1]] ^evt\n",
        "- [ ] **1900-1930** School pickup #off ^pickup\n",
        "\n",
        "## Pomodoros\n",
        "- [x] (**0800-0830** [t:: 30m]) — BUILD\n",
        "\t- 🍅 [[work#^wip]]\n",
        "\t- 🍅 [[#^pickup]]\n",
        "- [ ] (**0930-1000** [t:: 30m]) — BUILD\n",
        "\t- [[work#^wip|Fix café]]\n",
        "\t- 🍅 ~~[[work#^wip]]~~ #\n",
        "\t- [[work#^armed]]\n",
        "\t- [[#^evt]]\n",
        "\t- [[2026/20261222#^pickup]]\n",
        "\t- ![[work#^wip]]\n",
        "\t- See [[work#^wip]]\n",
        "\t- a note\n",
        "\t\t- [[work#^wip]]\n",
        "\t```\n",
        "\t- [[work#^wip]]\n",
        "\t```\n",
        "\t%%\n",
        "\t- [[work#^wip]]\n",
        "\t%%\n",
    );
    let work = concat!(
        "---\ntype: \"[[area]]\"\noffclock: true\n---\n## Tasks\n",
        "- [/] #task TODO: finish [[agents/2026/a1]] ^wip\n",
        "- [ ] #task TODO: pick host #agent ^armed\n",
    );
    let fx = Fixture::new(
        day,
        &[("work.md", work), ("agents/2026/a1.md", RUNNING_AGENT_A1)],
    );
    // Adjust the open running Pomodoro so its block is emitted in `pomodoro_blocks`.
    // Also add a note under the closed session via `+1`? No, adjust the open one first.
    let json = fx.run("+1", true);
    let blocks = json["pomodoro_blocks"].as_array().expect("pomodoro_blocks");
    assert_eq!(blocks.len(), 1, "{json}");
    let lines = blocks[0]["lines"].as_array().expect("lines");

    // 1. Aliased multibyte unstruck link under today's open Pomodoro -> ◐ + agent + todo + off_clock.
    let alias_row = lines
        .iter()
        .find(|row| row["text"] == "\t- [[work#^wip|Fix café]]")
        .expect("alias row");
    assert_eq!(slice_link_range(alias_row), Some("[[work#^wip|Fix café]]"));
    assert_eq!(
        mark_kinds(alias_row),
        vec!["in_progress", "agent", "todo", "off_clock"]
    );
    assert_eq!(mark_by_kind(alias_row, "todo").unwrap()["text"], "TODO 1");
    assert_eq!(mark_by_kind(alias_row, "todo").unwrap()["style"], "todo");
    assert_eq!(
        mark_by_kind(alias_row, "off_clock").unwrap()["label"],
        "Off-clock · from work"
    );

    // 2. `🍅 ~~[[...]]~~ #`: link_range includes `~~`, excludes `🍅 ` and ` #`;
    //    struck link loses ◐ while keeping agent, todo, off_clock.
    let struck_row = lines
        .iter()
        .find(|row| row["text"] == "\t- 🍅 ~~[[work#^wip]]~~ #")
        .expect("struck row");
    assert_eq!(slice_link_range(struck_row), Some("~~[[work#^wip]]~~"));
    assert_eq!(mark_kinds(struck_row), vec!["agent", "todo", "off_clock"]);

    // 3. Armed `#agent` task: ledger link pill says `TODO 1` (never `⚠`), plus `@apollo`.
    let armed_row = lines
        .iter()
        .find(|row| row["text"] == "\t- [[work#^armed]]")
        .expect("armed row");
    assert_eq!(slice_link_range(armed_row), Some("[[work#^armed]]"));
    assert_eq!(mark_kinds(armed_row), vec!["agent", "todo", "off_clock"]);
    assert_eq!(mark_by_kind(armed_row, "agent").unwrap()["text"], "@apollo");
    assert_eq!(mark_by_kind(armed_row, "todo").unwrap()["text"], "TODO 1");
    assert_eq!(mark_by_kind(armed_row, "todo").unwrap()["style"], "todo");

    // 4. Same-note Event Task (`[[#^evt]]`): event_time + ◐ + agent.
    let evt_row = lines
        .iter()
        .find(|row| row["text"] == "\t- [[#^evt]]")
        .expect("evt row");
    assert_eq!(slice_link_range(evt_row), Some("[[#^evt]]"));
    assert_eq!(
        mark_kinds(evt_row),
        vec!["event_time", "in_progress", "agent"]
    );
    assert_eq!(
        mark_by_kind(evt_row, "event_time").unwrap()["text"],
        "1830-1900"
    );
    assert_eq!(
        mark_by_kind(evt_row, "event_time").unwrap()["style"],
        "pill"
    );

    // 5. Explicit same-note path (`[[2026/20261222#^pickup]]`) to hand-written
    //    timed Event Task without `#task` and with `#off`: dashed event_time + off_clock.
    let pickup_row = lines
        .iter()
        .find(|row| row["text"] == "\t- [[2026/20261222#^pickup]]")
        .expect("pickup row");
    assert_eq!(
        slice_link_range(pickup_row),
        Some("[[2026/20261222#^pickup]]")
    );
    assert_eq!(mark_kinds(pickup_row), vec!["event_time", "off_clock"]);
    assert_eq!(
        mark_by_kind(pickup_row, "event_time").unwrap()["style"],
        "dashed"
    );
    assert_eq!(
        mark_by_kind(pickup_row, "event_time").unwrap()["label"],
        "Event · 1900-1930 · off-clock"
    );

    // 6. Embeds, prose, deeper bullets, fenced lines, and `%%` comments get no marks / no link_range.
    for skipped_text in [
        "\t- ![[work#^wip]]",
        "\t- See [[work#^wip]]",
        "\t\t- [[work#^wip]]",
    ] {
        let row = lines
            .iter()
            .find(|row| row["text"] == skipped_text)
            .unwrap_or_else(|| panic!("missing {skipped_text}"));
        assert!(row.get("marks").is_none(), "{skipped_text}: {row}");
        assert!(row.get("link_range").is_none(), "{skipped_text}: {row}");
    }
    // Every fenced / commented `- [[work#^wip]]` row must stay unmarked.
    let bare_wip_rows: Vec<&Value> = lines
        .iter()
        .filter(|row| row["text"] == "\t- [[work#^wip]]")
        .collect();
    assert_eq!(bare_wip_rows.len(), 2, "fence + comment rows: {lines:?}");
    for row in bare_wip_rows {
        assert!(row.get("marks").is_none(), "non-content row marked: {row}");
        assert!(row.get("link_range").is_none(), "non-content range: {row}");
    }
}

#[test]
fn close_card_keeps_robot_completed_loses_it_carried_keeps_it() {
    let day = concat!(
        "## Events\n",
        "- [ ] **1100-1130** Sync #off ^sync\n",
        "\n",
        "## Pomodoros\n",
        "- [ ] (**0930-1000** [t:: 30m]) — BUILD\n",
        "\t- [[work#^done-me]]\n",
        "\t- [[work#^carry-me]]\n",
        "\t- [[#^sync]]\n",
    );
    let work = concat!(
        "---\ntype: \"[[area]]\"\noffclock: true\n---\n## Tasks\n",
        "- [/] #task Finish report [[agents/2026/a1]] ^done-me\n",
        "- [/] #task Keep going [[agents/2026/a2]] ^carry-me\n",
    );
    let fx = Fixture::new(
        day,
        &[
            ("work.md", work),
            ("agents/2026/a1.md", RUNNING_AGENT_A1),
            ("agents/2026/a2.md", REVIEW_AGENT_A2),
        ],
    );
    // Close session: complete #1 (`^done-me`), carry #2 (`^carry-me`) and #3 (`^sync`).
    let json = fx.run("x2,3!1", true);

    // Close card rows keep their pre-close robots (both #1 and #2).
    let close_tasks = json["pomodoro_close"]["tasks"]
        .as_array()
        .expect("close tasks");
    let done_card = close_tasks
        .iter()
        .find(|t| t["block_id"] == "done-me")
        .expect("done-me card");
    let carry_card = close_tasks
        .iter()
        .find(|t| t["block_id"] == "carry-me")
        .expect("carry-me card");
    assert_eq!(mark_kinds(done_card), vec!["agent"]);
    assert_eq!(mark_by_kind(done_card, "agent").unwrap()["glyph"], "robot");
    assert_eq!(mark_kinds(carry_card), vec!["agent"]);
    assert_eq!(mark_by_kind(carry_card, "agent").unwrap()["glyph"], "robot");

    // In `pomodoro_blocks`:
    // - Closed session: completed `~~[[work#^done-me]]~~` loses its robot (keeps off_clock only);
    //   carried `[[work#^carry-me]]` keeps its robot + off_clock (no ◐ in closed session);
    //   event `[[#^sync]]` keeps dashed event_time + off_clock in closed session.
    // - Open continuation: carried `[[work#^carry-me]]` keeps its robot + off_clock AND gets ◐!
    let blocks = json["pomodoro_blocks"].as_array().expect("pomodoro_blocks");
    let closed_block = blocks
        .iter()
        .find(|b| b["status"] == "completed")
        .expect("closed block");
    let closed_done_row = closed_block["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["change"] != "removed"
                && r["text"].as_str().unwrap().contains("done-me")
        })
        .expect("closed done-me row");
    assert_eq!(
        mark_kinds(closed_done_row),
        vec!["off_clock"],
        "completed task must lose its robot: {closed_done_row}"
    );
    assert_eq!(
        slice_link_range(closed_done_row),
        Some("~~[[work#^done-me]]~~")
    );
    let closed_carry_row = closed_block["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["change"] != "removed"
                && r["text"].as_str().unwrap().contains("carry-me")
        })
        .expect("closed carry-me row");
    assert_eq!(
        mark_kinds(closed_carry_row),
        vec!["agent", "off_clock"],
        "carried task in closed session keeps robot and off_clock without ◐: {closed_carry_row}"
    );
    let closed_evt_row = closed_block["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["change"] != "removed"
                && r["text"].as_str().unwrap().contains("#^sync")
        })
        .expect("closed sync row");
    assert_eq!(mark_kinds(closed_evt_row), vec!["event_time", "off_clock"]);

    let next_block = blocks
        .iter()
        .find(|b| b["status"] == "queued")
        .expect("queued continuation");
    let next_carry_row = next_block["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["change"] != "removed"
                && r["text"].as_str().unwrap().contains("carry-me")
        })
        .expect("next carry-me row");
    assert_eq!(
        mark_kinds(next_carry_row),
        vec!["in_progress", "agent", "off_clock"],
        "carried task in open continuation keeps robot + off_clock and gets ◐: {next_carry_row}"
    );
}

#[test]
fn new_agent_task_shows_machine_immediately_and_deduplicates_with_task_blocks()
{
    let day = "## Pomodoros\n- [ ] () — WORK\n";
    let fx = Fixture::new(
        day,
        &[("work.md", AREA), ("agents/2026/a1.md", RUNNING_AGENT_A1)],
    );

    // 1. Plain new `#agent` task shows `@apollo` immediately in `preview_rows`.
    let json = fx.run("Ship it @work %o:agent", true);
    let row = &json["preview_rows"][0];
    assert_eq!(mark_kinds(row), vec!["agent"], "{json}");
    assert_eq!(mark_by_kind(row, "agent").unwrap()["text"], "@apollo");
    assert_eq!(mark_by_kind(row, "agent").unwrap()["hue"], "orange");
    assert!(mark_by_kind(row, "agent").unwrap().get("glyph").is_none());

    // 2. New `#agent` task with TODO shows `@apollo` and armed `⚠ TODO 1`.
    let json = fx.run("TODO: pick host @work %o:agent", true);
    let row = &json["preview_rows"][0];
    assert_eq!(mark_kinds(row), vec!["agent", "todo"], "{json}");
    assert_eq!(mark_by_kind(row, "todo").unwrap()["text"], "⚠ TODO 1");
    assert_eq!(mark_by_kind(row, "todo").unwrap()["style"], "todo_armed");

    // 3. New project `^prj` without `preview_rows` uses item-level `marks` fallback.
    let json = fx.run("TODO: launch it [[agents/2026/a1]] @work^launch@", true);
    assert!(json.get("preview_rows").is_none(), "{json}");
    assert_eq!(mark_kinds(&json), vec!["agent", "todo"], "{json}");
    assert_eq!(mark_by_kind(&json, "agent").unwrap()["glyph"], "robot");
    assert_eq!(mark_by_kind(&json, "todo").unwrap()["text"], "TODO 1");
    assert_eq!(mark_by_kind(&json, "todo").unwrap()["style"], "todo");

    // 4. Deduplication: when a second item edits the new task, `task_blocks`
    //    carries `marks` and `preview_rows` omits `marks`.
    let json =
        fx.run("Ship it @work^ship %o:agent\n\n- a note @work+ship", true);
    let block_line = &json["task_blocks"][0]["lines"][0];
    assert_eq!(mark_kinds(block_line), vec!["agent"], "{json}");
    let item0_row0 = &json["captures"][0]["preview_rows"][0];
    assert!(
        item0_row0.get("marks").is_none(),
        "carded task must not duplicate marks in preview_rows: {json}"
    );
}

#[test]
fn pre_change_marks_on_start_toggle_link_complete_project_links_and_offers() {
    let day = concat!(
        "## Pomodoros\n",
        "- [ ] () — BUILD\n",
        "\t- [[work#^t1]]\n",
        "\t- [[work#^t2]]\n",
    );
    let work = concat!(
        "---\ntype: \"[[area]]\"\n---\n## Tasks\n",
        "- [ ] #task First TODO: check [[agents/2026/a1]] [id:: work__t1] ^t1\n",
        "- [ ] #task Second [[agents/2026/a2]] [id:: work__t2] ^t2\n",
        "- [?] #task Blocked armed #agent ^blk\n",
        "- [ ] #task ID-less note pull [[agents/2026/a1]]\n",
        "- [/] #task Parent [[agents/2026/a1]] [id:: work__parent] ^parent\n",
        "\t- ![[work#^child]]\n",
        "\t- ![[work#^wait-child]]\n",
        "- [ ] #task Child [[agents/2026/a2]] ^child\n",
        "- [?] #task Waiting child [[agents/2026/a2]] [dependsOn:: work__t2] ^wait-child\n",
        "\t- ⛓️ **DEPENDS ON:** [[work#^t2]]\n",
        "- [?] #task Follow up [[agents/2026/a2]] [dependsOn:: work__parent] ^follow\n",
        "\t- ⛓️ **DEPENDS ON:** [[work#^parent]]\n",
        "- [?] #task Still blocked [[agents/2026/a1]] [dependsOn:: work__parent, work__t2] ^still\n",
        "\t- ⛓️ **DEPENDS ON:** [[work#^parent]] • [[work#^t2]]\n",
    );
    let fx = Fixture::new(
        day,
        &[
            ("work.md", work),
            ("agents/2026/a1.md", RUNNING_AGENT_A1),
            ("agents/2026/a2.md", REVIEW_AGENT_A2),
        ],
    );

    // 1. Start with drop (`=BUILD~2`): both kept `tasks[]` and `dropped[]` have marks,
    //    while the removed row in `pomodoro_blocks` carries neither `marks` nor `link_range`.
    let start_json = fx.run("=BUILD~2", true);
    let kept = &start_json["pomodoro_start"]["tasks"][0];
    let dropped = &start_json["pomodoro_start"]["dropped"][0];
    assert_eq!(mark_kinds(kept), vec!["agent", "todo"], "{start_json}");
    assert_eq!(mark_kinds(dropped), vec!["agent"], "{start_json}");
    let removed_row = start_json["pomodoro_blocks"][0]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["change"] == "removed")
        .expect("dropped removed row");
    assert!(
        removed_row.get("marks").is_none(),
        "removed ledger row must have no marks: {removed_row}"
    );
    assert!(
        removed_row.get("link_range").is_none(),
        "removed ledger row must have no link_range: {removed_row}"
    );

    // 2. Toggle (`@work+t1`): item-level `marks` has pre-toggle marks.
    let toggle_json = fx.run("@work+t1", true);
    assert_eq!(
        mark_kinds(&toggle_json),
        vec!["agent", "todo"],
        "{toggle_json}"
    );

    // 2b. Toggle blocked armed task (`@work+blk!`): pre-toggle item marks keep
    //     `"once unblocked"` while the final `pomodoro_blocks` ledger row
    //     reflects the unblocked Next state.
    let blk_toggle = fx.run("@work+blk!", true);
    assert!(
        mark_by_kind(&blk_toggle, "agent").unwrap()["label"]
            .as_str()
            .unwrap()
            .contains("once unblocked"),
        "pre-toggle mark should reflect blocked state: {blk_toggle}"
    );
    let blk_ledger_row = blk_toggle["pomodoro_blocks"][0]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["text"] == "\t- [[work#^blk]]")
        .expect("added blk ledger row");
    assert!(
        !mark_by_kind(blk_ledger_row, "agent").unwrap()["label"]
            .as_str()
            .unwrap()
            .contains("once unblocked"),
        "final ledger mark should reflect unblocked Next state: {blk_toggle}"
    );

    // 3. Link (`@work:t2#WORK`): item-level `marks` has pre-link marks.
    let link_json = fx.run("@work:t2#WORK", true);
    assert_eq!(mark_kinds(&link_json), vec!["agent"], "{link_json}");

    // 4. Complete (`!work:parent`): root, subtask, left_open, unblocked/offer, and still_blocked all carry marks!
    let complete_json = fx.run("!work:parent", true);
    let tc = &complete_json["task_complete"];
    assert_eq!(mark_kinds(tc), vec!["agent"], "root complete: {tc}");
    assert_eq!(
        mark_kinds(&tc["subtasks"][0]),
        vec!["agent"],
        "closed subtask: {tc}"
    );
    assert_eq!(
        mark_kinds(&tc["subtasks_left_open"][0]),
        vec!["agent"],
        "left open subtask: {tc}"
    );
    assert_eq!(
        mark_kinds(&tc["unblocked"][0]),
        vec!["agent"],
        "unblocked offer: {tc}"
    );
    assert_eq!(
        mark_kinds(&tc["still_blocked"][0]),
        vec!["agent"],
        "still blocked: {tc}"
    );
    // Final `task_blocks` drops the robot on the closed root (`^parent`).
    let root_block = complete_json["task_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["block_id"] == "parent")
        .expect("parent block");
    assert!(
        root_block["lines"][0].get("marks").is_none(),
        "completed root loses robot in task_blocks: {root_block}"
    );

    // 5. Offer verdict (`-x 1`) preserves pre-verdict marks on the offer row
    //    while `task_blocks` shows the closed state without robot.
    let mut verdict_req = fx.request("!work:parent", true);
    verdict_req.complete_offers = vec!["1".to_string()];
    let verdict_json = fx.run_req(verdict_req).expect("verdict preview");
    let offered = &verdict_json["task_complete"]["unblocked"][0];
    assert_eq!(offered["offer"]["verdict"], "done");
    assert_eq!(
        mark_kinds(offered),
        vec!["agent"],
        "offer row keeps pre-verdict robot: {offered}"
    );
    let follow_block = verdict_json["task_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["block_id"] == "follow")
        .expect("follow block");
    assert!(
        follow_block["lines"][0].get("marks").is_none(),
        "closed offered task loses robot in task_blocks: {follow_block}"
    );

    // 6. Offer choice contract preserved (`--require-pull-in-choice` and `-p 1`).
    let mut require_req = fx.request("!work:parent", false);
    require_req.require_pull_in_choice = true;
    let err = fx
        .run_req(require_req)
        .expect_err("must still require pull-in choice");
    assert_eq!(err.code.as_deref(), Some("pull_in_choice_required"));

    let mut pick_req = fx.request("!work:parent", true);
    pick_req.pull_in = Some(PullInPicks::Tokens {
        numbers: vec![1],
        keys: Vec::new(),
    });
    let picked = fx.run_req(pick_req).expect("pull-in pick 1");
    assert_eq!(picked["pull_in"]["picked_count"], 1);
    assert_eq!(
        picked["task_complete"]["unblocked"][0]["offer"]["selected"],
        true
    );
    assert_eq!(
        mark_kinds(&picked["task_complete"]["unblocked"][0]),
        vec!["agent"]
    );

    // 6b. Note-pull offers (including an ID-less row) carry marks via line fallback.
    let pull_json = fx.run("@work", true);
    let pull_rows = pull_json["note_pull"]["successors"]
        .as_array()
        .expect("note_pull successors");
    let idless = pull_rows
        .iter()
        .find(|r| {
            r["block_id"] == ""
                && r["text"].as_str().unwrap().contains("ID-less")
        })
        .expect("idless offer row");
    assert_eq!(mark_kinds(idless), vec!["agent"], "idless offer: {idless}");

    // 7. Project links & moved tasks carry marks.
    let proj_json = fx.run(
        "Launch @work^launch@\n- TODO: new step [[agents/2026/a1]] :step\n- ^t2",
        true,
    );
    let pn = &proj_json["project_note"];
    let step_link = pn["task_links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["block_id"] == "step")
        .expect("step link");
    assert_eq!(mark_kinds(step_link), vec!["agent", "todo"], "{pn}");
    let moved_t2 = pn["moved_tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["block_id"] == "t2")
        .expect("moved t2");
    assert_eq!(mark_kinds(moved_t2), vec!["agent"], "{pn}");
}

#[test]
fn marks_stay_out_of_writes_and_confirmation_digests() {
    let day = "## Pomodoros\n- [ ] () — BUILD\n";
    let work = concat!(
        "---\ntype: \"[[area]]\"\n---\n## Tasks\n",
        "- [ ] #task TODO: pick host [[agents/2026/a1]] [id:: work__t1] ^t1\n",
        "- [?] #task Follow up [[agents/2026/a1]] [dependsOn:: work__t1] ^f1\n",
        "\t- ⛓️ **DEPENDS ON:** [[work#^t1]]\n",
    );

    // Fixture WITH agent note (produces robot marks) vs WITHOUT agent note (no robot marks).
    let with_agent = Fixture::new(
        day,
        &[("work.md", work), ("agents/2026/a1.md", RUNNING_AGENT_A1)],
    );
    let without_agent = Fixture::new(day, &[("work.md", work)]);

    // 1. `agent_todo.digest` is unaffected by marks.
    let armed_with = with_agent.run("@work+t1 %o:agent", true);
    let armed_without = without_agent.run("@work+t1 %o:agent", true);
    assert_eq!(
        mark_kinds(&armed_with["task_blocks"][0]["lines"][0]),
        vec!["agent", "todo"]
    );
    assert!(
        armed_with["agent_todo"]["digest"].is_string(),
        "{armed_with}"
    );
    assert_eq!(
        armed_with["agent_todo"]["digest"],
        armed_without["agent_todo"]["digest"]
    );

    // 2. `offer.key` is unaffected by marks.
    let comp_with = with_agent.run("!work:t1", true);
    let comp_without = without_agent.run("!work:t1", true);
    assert_eq!(
        comp_with["task_complete"]["unblocked"][0]["offer"]["key"].as_str(),
        Some("work.md#^f1"),
        "{comp_with}"
    );
    assert_eq!(
        comp_with["task_complete"]["unblocked"][0]["offer"]["key"],
        comp_without["task_complete"]["unblocked"][0]["offer"]["key"]
    );

    // 3. Vault writes stay clean (no mark glyphs/pills/machines written).
    let committed = with_agent.run("Ship it @work:ship %o:agent", false);
    assert_eq!(mark_kinds(&committed["preview_rows"][0]), vec!["agent"]);
    let written_work = with_agent.read("work.md");
    let written_day = with_agent.read("2026/20261222.md");
    assert!(!written_work.contains("@apollo"), "{written_work}");
    assert!(!written_day.contains("@apollo"), "{written_day}");
    assert!(!written_day.contains('◐'), "{written_day}");
}

#[test]
fn past_daily_note_omits_in_progress_while_keeping_other_ledger_marks() {
    let temp = tempfile::tempdir().expect("tempdir");
    let vault = temp.path().join("vault");
    let write = |path: PathBuf, text: &str| {
        fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        fs::write(path, text).expect("write");
    };
    let plugin = ".obsidian/plugins/obsidian-tasks-plugin/data.json";
    write(vault.join(plugin), TASKS_PLUGIN_DATA_JSON);
    let past_day = vault.join("2026/20261221.md");
    write(
        past_day.clone(),
        concat!(
            "## Events\n",
            "- [/] #task **1830-1900** Retro #off ^retro\n",
            "\n",
            "## Pomodoros\n",
            "- [ ] (**0930-1000** [t:: 30m]) — BUILD\n",
            "\t- [[work#^wip]]\n",
            "\t- [[#^retro]]\n",
        ),
    );
    write(
        vault.join("work.md"),
        "---\ntype: \"[[area]]\"\noffclock: true\n---\n## Tasks\n\
         - [/] #task TODO: wrap [[agents/2026/a1]] ^wip\n",
    );
    write(vault.join("agents/2026/a1.md"), RUNNING_AGENT_A1);
    let config = temp.path().join("config.yml");
    write(config.clone(), CONFIG);
    let state = temp.path().join("state");
    let _env = TestEnvGuard::set(&[
        ("XDG_STATE_HOME", Some(state.as_os_str())),
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_DAY_FILE", Some(past_day.as_os_str())),
        // Today is 2026-12-22, so 2026/20261221.md is a past daily note.
        ("BOB_NOW", Some(OsStr::new("2026-12-22 10:00:00"))),
        ("TZ", Some(OsStr::new("UTC0"))),
        ("BOB_TEST_AGENT_NAME", None),
        ("HOSTNAME", Some(OsStr::new("apollo"))),
    ]);
    let req = make_request(&vault, "+1", true);
    let result = capture_with_sase_blocks(req).expect("past day adjust");
    let json = serde_json::to_value(result).expect("json");
    let lines = json["pomodoro_blocks"][0]["lines"].as_array().unwrap();
    let wip_row = lines
        .iter()
        .find(|r| r["text"] == "\t- [[work#^wip]]")
        .expect("wip row");
    assert_eq!(
        mark_kinds(wip_row),
        vec!["agent", "todo", "off_clock"],
        "past daily note must omit in_progress (◐): {wip_row}"
    );
    let retro_row = lines
        .iter()
        .find(|r| r["text"] == "\t- [[#^retro]]")
        .expect("retro row");
    assert_eq!(
        mark_kinds(retro_row),
        vec!["event_time", "off_clock"],
        "past daily note keeps event_time and off_clock without ◐: {retro_row}"
    );
}
