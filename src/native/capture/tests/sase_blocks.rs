//! Planner and commit tests for `capture-edits` (Zone 4 `sase` block edits).
use super::*;
use crate::native::env::TestEnvGuard;
use std::ffi::OsStr;

fn test_config_with_agent_env() -> &'static str {
    "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n"
}

pub(super) const TASKS_PLUGIN_DATA_JSON: &str = r##"{
  "globalFilter": "#task",
  "statusSettings": {
    "coreStatuses": [
      {"symbol": " ", "name": "Todo", "nextStatusSymbol": "x", "availableAsCommand": true, "type": "TODO"},
      {"symbol": "x", "name": "Done", "nextStatusSymbol": " ", "availableAsCommand": true, "type": "DONE"}
    ],
    "customStatuses": [
      {"symbol": "/", "name": "In Progress", "nextStatusSymbol": "x", "availableAsCommand": true, "type": "IN_PROGRESS"},
      {"symbol": "*", "name": "Next", "nextStatusSymbol": "x", "availableAsCommand": true, "type": "ON_HOLD"},
      {"symbol": "?", "name": "Blocked", "nextStatusSymbol": " ", "availableAsCommand": true, "type": "ON_HOLD"},
      {"symbol": "-", "name": "Canceled", "nextStatusSymbol": " ", "availableAsCommand": true, "type": "CANCELLED"}
    ]
  }
}"##;

fn setup_vault(
    dir: &tempfile::TempDir,
    files: &[(&str, &str)],
) -> (PathBuf, PathBuf) {
    let vault = dir.path().join("vault");
    let config_dir = dir.path().join("xdg");
    let bob_cfg_dir = config_dir.join("bob");
    std::fs::create_dir_all(
        vault.join(".obsidian/plugins/obsidian-tasks-plugin"),
    )
    .expect("create tasks plugin dir");
    std::fs::write(
        vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        TASKS_PLUGIN_DATA_JSON,
    )
    .expect("write tasks plugin data.json");
    std::fs::create_dir_all(&bob_cfg_dir).expect("create config dir");
    let config_file = bob_cfg_dir.join("config.yaml");
    std::fs::write(&config_file, test_config_with_agent_env())
        .expect("write config");
    for (rel, contents) in files {
        let path = vault.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(&path, contents).expect("write fixture file");
    }
    (vault, config_file)
}

fn base_env(config: &Path, agent: Option<&str>) -> TestEnvGuard {
    let state = config.with_file_name("state");
    TestEnvGuard::set(&[
        ("XDG_STATE_HOME", Some(state.as_os_str())),
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-10-07 13:40:00"))),
        ("TZ", Some(OsStr::new("UTC0"))),
        ("BOB_TEST_AGENT_NAME", agent.map(OsStr::new)),
        ("HOSTNAME", Some(OsStr::new("Apollo Test"))),
    ])
}

pub(super) fn make_request(
    vault: &Path,
    raw_text: &str,
    dry_run: bool,
) -> CaptureRequest {
    CaptureRequest {
        bob_dir: vault.to_path_buf(),
        dry_run,
        copy_text: false,
        forced_clip: None,
        forced_destination_flags: Vec::new(),
        forced_route: None,
        forced_section: None,
        forced_sub_bullet_target: None,
        forced_drawer: None,
        inbox_routes: Vec::new(),
        move_in: None,
        mail_close: None,
        agent_todos: None,
        expect_clip_sha256: None,
        no_clip: true,
        no_ref: true,
        pull_in: None,
        jump_offer: None,
        complete_offers: Vec::new(),
        cancel_offers: Vec::new(),
        offer_verdicts: Vec::new(),
        carry: Vec::new(),
        refuse_override: false,
        require_inbox_route_choice: false,
        require_pull_in_choice: false,
        expect_past_windows: None,
        expect_took_zero: None,
        took: None,
        took_raw: None,
        argv: false,
        template_origin: None,
        raw_text: raw_text.to_string(),
        req_choice: false,
        req_selection: None,
        gap_note: None,
        selection: crate::native::task_complete::SuccessorSelection::None,
    }
}

fn run_sase(vault: &Path, raw_text: &str, dry_run: bool) -> CaptureResult {
    capture_with_sase_blocks(make_request(vault, raw_text, dry_run))
        .expect("capture_with_sase_blocks succeeds")
}

fn run_sase_err(vault: &Path, raw_text: &str, dry_run: bool) -> CaptureError {
    capture_with_sase_blocks(make_request(vault, raw_text, dry_run))
        .expect_err("capture_with_sase_blocks refuses")
}

/// Run a real dry-run planner pass AND real commit, asserting that the
/// staged dry-run snapshot for `rel` equals the committed bytes on disk.
fn preview_matches_commit(
    vault: &Path,
    rel: &str,
    raw_text: &str,
) -> (CaptureResult, CaptureResult, String) {
    let preview_batch = {
        let _scope = super::super::request_context::RequestScope::enter();
        plan_capture_batch_with_sase_blocks(
            &make_request(vault, raw_text, true),
            None,
        )
        .expect("plan dry run")
    };
    let predicted = preview_batch
        .text_files
        .iter()
        .find(|f| f.target.ends_with(rel))
        .map(|f| f.updated_target.clone());
    let preview = run_sase(vault, raw_text, true);
    let commit = run_sase(vault, raw_text, false);
    let committed =
        std::fs::read_to_string(vault.join(rel)).expect("read committed file");
    if let Some(predicted) = predicted {
        assert_eq!(
            committed, predicted,
            "preview vs commit mismatch for {rel}"
        );
    }
    (preview, commit, committed)
}

#[test]
fn new_task_creates_inert_draft_or_armed_task_with_zone3_recipe() {
    let dir = tempfile::tempdir().expect("tempdir");
    let day_rel = "2026/20261007.md";
    let (vault, cfg) = setup_vault(
        &dir,
        &[
            ("work.md", "# Tasks\n"),
            (
                day_rel,
                "## Pomodoros\n- [ ] (**0900-0950** [t:: 50m]) — FOCUS\n",
            ),
        ],
    );
    let _env = base_env(&cfg, None);
    let day_before = std::fs::read_to_string(vault.join(day_rel)).unwrap();

    // 1. Inert draft without %o:agent.
    let (preview, _commit, work_after_draft) = preview_matches_commit(
        &vault,
        "work.md",
        "@work Fix preview %sase: #plan",
    );
    let preview_json = serde_json::to_value(&preview).unwrap();
    assert_eq!(preview_json["kind"], "task");
    assert_eq!(preview_json["placement"], "inserted");
    assert!(preview_json.get("existing_sase_block").is_none());
    assert!(preview_json.get("inferred_route").is_none());
    let rows = preview_json["preview_rows"]
        .as_array()
        .expect("preview_rows");
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0]["role"], "parent");
    assert_eq!(rows[0]["depth"], 0);
    assert_eq!(rows[1]["text"], "\t```sase");
    assert_eq!(rows[1]["depth"], 1);
    assert_eq!(rows[1]["role"], "authored");
    assert_eq!(rows[2]["text"], "\t#plan");
    assert_eq!(rows[2]["depth"], 1);
    assert_eq!(rows[2]["role"], "authored");
    assert_eq!(rows[3]["text"], "\t```");
    assert_eq!(rows[3]["depth"], 1);
    assert_eq!(rows[3]["role"], "authored");
    assert_eq!(
        work_after_draft,
        concat!(
            "# Tasks\n\n",
            "- [ ] #task Fix preview [created_at:: 2026-10-07T13:40] [created::2026-10-07]\n",
            "\t```sase\n",
            "\t#plan\n",
            "\t```\n",
        )
    );
    // Inert draft never appears in bob agents requests.
    let reqs_draft = crate::native::agents::requests::scan_requests(
        &vault,
        "agents",
        &crate::native::agents::waits::WaitRule::default(),
    )
    .expect("scan requests");
    assert!(reqs_draft.requests.is_empty());

    // 2. Armed new task with %o:agent %sase: #plan. Its day link is the only
    // other write.
    let (_p2, _c2, work_after_armed) = preview_matches_commit(
        &vault,
        "work.md",
        "@work^arm Arm preview %o:agent %sase: #plan",
    );
    assert_eq!(
        work_after_armed,
        concat!(
            "# Tasks\n\n",
            "- [ ] #task Fix preview [created_at:: 2026-10-07T13:40] [created::2026-10-07]\n",
            "\t```sase\n",
            "\t#plan\n",
            "\t```\n",
            "- [*] #task Arm preview [fresh:: 2026-10-07] [created_at:: 2026-10-07T13:40] #agent [created::2026-10-07] ^arm\n",
            "\t```sase\n",
            "\t#plan\n",
            "\t```\n",
        )
    );
    let reqs_armed = crate::native::agents::requests::scan_requests(
        &vault,
        "agents",
        &crate::native::agents::waits::WaitRule::default(),
    )
    .expect("scan requests");
    assert_eq!(reqs_armed.requests.len(), 1);
    assert!(reqs_armed.requests[0].eligible);
    assert_eq!(reqs_armed.requests[0].sase_block.state, "present");
    assert_eq!(
        reqs_armed.requests[0].sase_block.text.as_deref(),
        Some("#plan")
    );
    assert_eq!(
        std::fs::read_to_string(vault.join(day_rel)).unwrap(),
        format!("{day_before}- [ ] ()\n\t- [[work#^arm]]\n")
    );
}

#[test]
fn new_task_inserts_recipe_once_in_zone3_after_reqs_notes_links_and_fences() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (vault, cfg) = setup_vault(
        &dir,
        &[
            (
                "work.md",
                "# Tasks\n- [ ] #task Pre ^pre\n- [ ] #task Rel ^rel\n",
            ),
            ("other.md", "# Tasks\n- [ ] #task BlockMe ^blk\n"),
        ],
    );
    let _env = base_env(&cfg, None);

    let draft = concat!(
        "@work Ship release %o:agent %s3 &work:pre *other:blk ~work:rel\n",
        "- [ ] Check CI\n",
        "- loose context\n",
        "```sase\n",
        "+demo\n",
        "- inner dash line\n",
        "```\n",
    );
    let (preview, _commit, committed) =
        preview_matches_commit(&vault, "work.md", draft);
    let preview_json = serde_json::to_value(&preview).unwrap();
    let rows = preview_json["preview_rows"]
        .as_array()
        .expect("preview_rows");
    // `- inner dash line` inside the SASE fence must stay at fence depth 1.
    let inner_row = rows
        .iter()
        .find(|row| row["text"] == "\t- inner dash line")
        .expect("inner dash row");
    assert_eq!(inner_row["depth"], 1, "{inner_row}");
    assert_eq!(inner_row["role"], "authored", "{inner_row}");

    assert_eq!(committed.matches("```sase").count(), 1, "{committed}");
    let ship_pos =
        committed
            .find("- [?] #task Ship release")
            .unwrap_or_else(|| {
                panic!("missing blocked Ship release in:\n{committed}")
            });
    let ship_block = &committed[ship_pos..];
    assert!(
        ship_block.contains("[scheduled::2026-10-10]"),
        "{ship_block}"
    );
    let depends_pos = ship_block
        .find("⛓️ **DEPENDS ON:**")
        .unwrap_or_else(|| panic!("missing DEPENDS ON in:\n{ship_block}"));
    let blocks_pos = ship_block
        .find("🧱 **BLOCKS:**")
        .unwrap_or_else(|| panic!("missing BLOCKS in:\n{ship_block}"));
    let links_pos = ship_block
        .find("🪢 **LINKS:**")
        .unwrap_or_else(|| panic!("missing LINKS in:\n{ship_block}"));
    let sase_pos = ship_block
        .find("\t```sase")
        .unwrap_or_else(|| panic!("missing sase fence in:\n{ship_block}"));
    let req_pos = ship_block
        .find("- [ ] Check CI")
        .unwrap_or_else(|| panic!("missing req in:\n{ship_block}"));
    let notes_pos = ship_block
        .find("- **Notes**")
        .unwrap_or_else(|| panic!("missing Notes in:\n{ship_block}"));
    // Canonical order: Zone 3 ManagedLinks < Zone 4 SaseBlock < Zone 5 Reqs < Zone 6 Authored Notes.
    assert!(depends_pos < sase_pos, "{ship_block}");
    assert!(blocks_pos < sase_pos, "{ship_block}");
    assert!(links_pos < sase_pos, "{ship_block}");
    assert!(sase_pos < req_pos, "{ship_block}");
    assert!(req_pos < notes_pos, "{ship_block}");

    // New task in a 2-space indented note with embedded triple backticks uses 2 spaces and 4 ticks.
    std::fs::write(
        vault.join("spaced.md"),
        "# Tasks\n- [ ] #task Existing ^ex\n  - existing note\n",
    )
    .unwrap();
    run_sase(
        &vault,
        "@spaced Wrap fence\n````sase\n#plan\n```\nexample\n```\n````\n",
        false,
    );
    let spaced = std::fs::read_to_string(vault.join("spaced.md")).unwrap();
    assert!(
        spaced.contains("  ````sase\n  #plan\n  ```\n  example\n  ```\n  ````"),
        "{spaced}"
    );
}

#[test]
fn existing_task_set_arm_replace_clear_noop_and_preserves_state_and_missing_eof_newline(
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let day_rel = "2026/20261007.md";
    let initial_day =
        "## Pomodoros\n- [ ] (**0900-0950** [t:: 50m]) — FOCUS\n  - [[work#^preview]]\n";
    let initial_work = concat!(
        "# Tasks\n",
        "- [ ] #task Unrelated first ^u1\n",
        "\t- keep unrelated\n",
        "- [*] #task Fix preview [scheduled::2026-10-07] [due::2026-10-10] ^preview\n",
        "\t- ⛓️ **DEPENDS ON:** [[other#^dep]]\n",
        "\t- 🪢 **LINKS:** [[work#^u1]]\n",
        "\t- [ ] keep req\n",
        "\t- keep note\n",
        "- [ ] #task Unrelated last ^u2",
    );
    let initial_other = "# Tasks\n- [ ] #task Dep ^dep\n";
    let (vault, cfg) = setup_vault(
        &dir,
        &[
            ("work.md", initial_work),
            ("other.md", initial_other),
            (day_rel, initial_day),
        ],
    );
    let _env = base_env(&cfg, None);

    // Notice no trailing newline in work.md initially!
    assert!(!std::fs::read_to_string(vault.join("work.md"))
        .unwrap()
        .ends_with('\n'));

    // 1. Bare lookup before editing retains Ensure Next + exposes existing_sase_block + inferred_route.
    let lookup_preview = capture(make_request(&vault, "@work+preview", true))
        .expect("grammar 54 lookup dry run");
    let lookup_json = serde_json::to_value(&lookup_preview).unwrap();
    assert_eq!(lookup_json["kind"], "task_toggle", "{lookup_json}");
    assert_eq!(lookup_json["inferred_route"], "work", "{lookup_json}");
    assert_eq!(
        lookup_json["existing_sase_block"]["state"], "absent",
        "{lookup_json}"
    );

    // 2. Grammar 51 tag edit retained and exposes existing_sase_block + inferred_route on dry run.
    let tag_preview =
        capture(make_request(&vault, "@work+preview %o:off", true))
            .expect("grammar 54 tag edit dry run");
    let tag_json = serde_json::to_value(&tag_preview).unwrap();
    assert_eq!(tag_json["kind"], "task_tag");
    assert_eq!(tag_json["inferred_route"], "work");
    assert_eq!(tag_json["existing_sase_block"]["state"], "absent");

    // 3. Public grammar 54 writes a single-line recipe through the same preview contract.
    let g52_capture =
        capture(make_request(&vault, "@work+preview %sase: #plan", true))
            .expect("public grammar 54 recipe edit dry run");
    let g52_json = serde_json::to_value(&g52_capture).unwrap();
    assert_eq!(g52_json["kind"], "task_sase_block");
    assert_eq!(g52_json["existing_sase_block"]["state"], "absent");

    // 4. Child fence + `%o:agent` arms and sets recipe in one transaction, preserving missing EOF newline.
    let set_and_arm =
        "@work+preview %o:agent\n```sase\n#old\n- detail line\n```";
    let (preview_set, commit_set, after_set) =
        preview_matches_commit(&vault, "work.md", set_and_arm);
    assert!(
        !after_set.ends_with('\n'),
        "missing EOF newline preserved: {after_set:?}"
    );
    let preview_set_json = serde_json::to_value(&preview_set).unwrap();
    let commit_set_json = serde_json::to_value(&commit_set).unwrap();
    assert_eq!(preview_set_json["kind"], "task_sase_block");
    assert_eq!(preview_set_json["placement"], "updated");
    assert_eq!(preview_set_json["inferred_route"], "work");
    assert_eq!(preview_set_json["existing_sase_block"]["state"], "absent");
    assert!(commit_set_json.get("existing_sase_block").is_none());
    assert!(commit_set_json.get("inferred_route").is_none());
    let tb_lines = preview_set_json["task_blocks"][0]["lines"]
        .as_array()
        .expect("task_block lines");
    assert_eq!(
        preview_set_json["task_blocks"][0]["roles"],
        serde_json::json!(["tag_edited", "sase_block_edited"])
    );
    assert_eq!(tb_lines[0]["change"], "changed", "{tb_lines:?}");
    assert!(
        tb_lines.iter().any(|r| {
            r["change"] == "added"
                && r["text"] == "\t```sase"
                && r["depth"] == 1
        }),
        "{tb_lines:?}"
    );
    assert!(
        tb_lines.iter().any(|r| {
            r["change"] == "added"
                && r["text"] == "\t- detail line"
                && r["depth"] == 1
        }),
        "{tb_lines:?}"
    );
    assert_eq!(
        after_set,
        concat!(
            "# Tasks\n",
            "- [ ] #task Unrelated first ^u1\n",
            "\t- keep unrelated\n",
            "- [*] #task Fix preview #agent [scheduled::2026-10-07] [due::2026-10-10] ^preview\n",
            "\t- ⛓️ **DEPENDS ON:** [[other#^dep]]\n",
            "\t- 🪢 **LINKS:** [[work#^u1]]\n",
            "\t```sase\n",
            "\t#old\n",
            "\t- detail line\n",
            "\t```\n",
            "\t- [ ] keep req\n",
            "\t- keep note\n",
            "- [ ] #task Unrelated last ^u2",
        )
    );

    // 5. Bare lookup now shows existing_sase_block.state == "present".
    let lookup_present = run_sase(&vault, "@work+preview", true);
    let lp_json = serde_json::to_value(&lookup_present).unwrap();
    assert_eq!(lp_json["existing_sase_block"]["state"], "present");
    assert_eq!(
        lp_json["existing_sase_block"]["text"],
        "#old\n- detail line"
    );

    // 6. Replace only the recipe with `+demo %m:@xlarge #plan`.
    let (preview_rep, _c, after_rep) = preview_matches_commit(
        &vault,
        "work.md",
        "@work+preview %sase: +demo %m:@xlarge #plan",
    );
    let pr_json = serde_json::to_value(&preview_rep).unwrap();
    assert_eq!(pr_json["existing_sase_block"]["state"], "present");
    assert_eq!(
        pr_json["task_blocks"][0]["roles"],
        serde_json::json!(["sase_block_edited"])
    );
    let rep_lines = pr_json["task_blocks"][0]["lines"].as_array().unwrap();
    assert!(
        rep_lines.iter().any(|r| {
            r["change"] == "changed"
                && r["before"] == "\t#old"
                && r["text"] == "\t+demo %m:@xlarge #plan"
        }),
        "{rep_lines:?}"
    );
    assert!(
        rep_lines.iter().any(|r| {
            r["change"] == "removed" && r["text"] == "\t- detail line"
        }),
        "{rep_lines:?}"
    );
    assert!(after_rep.contains(
        "#task Fix preview #agent [scheduled::2026-10-07] [due::2026-10-10] ^preview"
    ));
    assert!(after_rep.contains("\t```sase\n\t+demo %m:@xlarge #plan\n\t```"));
    assert!(!after_rep.ends_with('\n'));

    // 7. No-op identical `%sase:` shows unchanged rows in task_blocks.
    let noop =
        run_sase(&vault, "@work+preview %sase: +demo %m:@xlarge #plan", true);
    let noop_json = serde_json::to_value(&noop).unwrap();
    assert_eq!(noop_json["placement"], "unchanged");
    let noop_lines = noop_json["task_blocks"][0]["lines"].as_array().unwrap();
    assert!(
        noop_lines.iter().all(|r| r["change"] == "unchanged"),
        "{noop_lines:?}"
    );

    // 8. `%sase!` clears only the recipe while preserving `#agent`, children, deps, links, and missing EOF newline.
    let (preview_clr, _c, after_clr) =
        preview_matches_commit(&vault, "work.md", "@work+preview %sase!");
    let clr_json = serde_json::to_value(&preview_clr).unwrap();
    let clr_lines = clr_json["task_blocks"][0]["lines"].as_array().unwrap();
    assert!(
        clr_lines
            .iter()
            .any(|r| r["change"] == "removed" && r["text"] == "\t```sase"),
        "{clr_lines:?}"
    );
    assert!(
        clr_lines.iter().any(|r| {
            r["change"] == "removed" && r["text"] == "\t+demo %m:@xlarge #plan"
        }),
        "{clr_lines:?}"
    );
    assert!(!after_clr.contains("```sase"));
    assert!(after_clr.contains(
        "#task Fix preview #agent [scheduled::2026-10-07] [due::2026-10-10] ^preview"
    ));
    assert!(!after_clr.ends_with('\n'));

    // Neither ledger nor other.md was ever modified.
    assert_eq!(
        std::fs::read_to_string(vault.join(day_rel)).unwrap(),
        initial_day
    );
    assert_eq!(
        std::fs::read_to_string(vault.join("other.md")).unwrap(),
        initial_other
    );
}

#[test]
fn preload_empty_tail_exposes_state_without_deleting_on_dry_run_and_refuses_commit(
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let initial_work = concat!(
        "# Tasks\n",
        "- [ ] #task Draft ^preview\n",
        "\t```sase\n",
        "\t+demo #plan\n",
        "\t```\n",
        "- [ ] #task Broken ^bad\n",
        "\t```sase\n",
        "\tunclosed recipe\n",
    );
    let (vault, cfg) = setup_vault(&dir, &[("work.md", initial_work)]);
    let _env = base_env(&cfg, None);

    // Dry-run preload on present block leaves it untouched and exposes existing_sase_block.
    let preload = run_sase(&vault, "@work+preview %sase:", true);
    let json = serde_json::to_value(&preload).unwrap();
    assert_eq!(json["kind"], "task_sase_block");
    assert_eq!(json["placement"], "unchanged");
    assert_eq!(json["inferred_route"], "work");
    assert_eq!(json["existing_sase_block"]["state"], "present");
    assert_eq!(json["existing_sase_block"]["text"], "+demo #plan");
    let rows = json["task_blocks"][0]["lines"].as_array().unwrap();
    assert!(rows.iter().all(|r| r["change"] == "unchanged"), "{rows:?}");
    assert_eq!(
        std::fs::read_to_string(vault.join("work.md")).unwrap(),
        initial_work
    );

    // Dry-run preload paired with %o:agent also does not delete existing recipe.
    let preload_armed = run_sase(&vault, "@work+preview %o:agent %sase:", true);
    let pa_json = serde_json::to_value(&preload_armed).unwrap();
    assert_eq!(pa_json["existing_sase_block"]["text"], "+demo #plan");
    assert!(pa_json["task_blocks"][0]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["text"] == "\t+demo #plan" && r["change"] == "unchanged"));

    // Dry-run preload on invalid block exposes invalid diagnostics without erroring or guessing.
    let preload_bad = run_sase(&vault, "@work+bad %sase:", true);
    let bad_json = serde_json::to_value(&preload_bad).unwrap();
    assert_eq!(bad_json["existing_sase_block"]["state"], "invalid");
    assert_eq!(
        bad_json["existing_sase_block"]["diagnostics"][0]["code"],
        "unclosed_sase_block"
    );

    // Real commit with empty tail still refuses incomplete_sase_block!
    let err = run_sase_err(&vault, "@work+preview %sase:", false);
    assert_eq!(err.code.as_deref(), Some("incomplete_sase_block"));
    assert_eq!(
        std::fs::read_to_string(vault.join("work.md")).unwrap(),
        initial_work
    );

    // Closed empty child fence refuses even on dry run!
    let fence_err =
        run_sase_err(&vault, "@work+preview\n```sase\n   \n```", true);
    assert_eq!(fence_err.code.as_deref(), Some("incomplete_sase_block"));
}

#[test]
fn rejects_bad_targets_tag_conflicts_invalid_blocks_and_legacy_mixes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let initial_work = concat!(
        "# Tasks\n",
        "- [ ] #task Open ^open\n",
        "- [ ] #task Planned #agent_plan ^planned\n",
        "\t```sase\n",
        "\t#plan\n",
        "\t```\n",
        "- [x] #task Done ^closed\n",
        "- [ ] #task Dup ^dup\n",
        "- [ ] #task Dup2 ^dup\n",
        "- Just a bullet ^notask\n",
        "- [ ] #task Broken ^invalid\n",
        "\t```sase\n",
        "\tunclosed\n",
    );
    let (vault, cfg) = setup_vault(&dir, &[("work.md", initial_work)]);
    let _env = base_env(&cfg, None);

    // Grammar/mix refusals.
    for bad in [
        "@work+a @work+b %sase: #plan",
        "@work+missing %sase: #plan",
        "@nope+open %sase: #plan",
        "@work+dup %sase: #plan",
        "@work+closed %sase: #plan",
        "@work+closed %sase!",
        "@work+notask %sase: #plan",
        "@work:open %sase: #plan",
        "^work:open\n```sase\n#plan\n```",
        "@work+open %o:off %sase: #plan",
        "@work+open %o:agent_plan %sase: #plan",
        "@work+open#Drawer %sase: #plan",
        "@work+open! %sase: #plan",
        "@work+open #fix %sase: #plan",
        "@work+open %s3 %sase: #plan",
        "@work+closed\n- child\n```sase\n#plan\n```",
        "@work+open %s3\n- child\n```sase\n#plan\n```",
    ] {
        let err = run_sase_err(&vault, bad, false);
        assert!(!err.message.is_empty(), "{bad}");
    }

    // Forced CLI flags with TaskSaseBlock refuse too.
    let mut forced = make_request(&vault, "@work+open %sase: #plan", false);
    forced.forced_drawer = Some("Notes".to_string());
    let forced_err = capture_with_sase_blocks(forced).unwrap_err();
    assert_eq!(forced_err.code.as_deref(), Some("unsupported_sase_block"));

    // A retired agent request on the stored task refuses before an active
    // agent tag or recipe edit can be staged.
    let conflict =
        run_sase_err(&vault, "@work+planned %o:agent %sase: #new", false);
    assert_eq!(conflict.code.as_deref(), Some("retired_agent_tag"));

    // Never overwrite an invalid existing block; paired %o:agent rolls back atomically too.
    for edit in [
        "@work+invalid %sase: #fix",
        "@work+invalid %sase!",
        "@work+invalid %o:agent %sase: #fix",
    ] {
        let err = run_sase_err(&vault, edit, true);
        assert_eq!(
            err.code.as_deref(),
            Some("sase_invalid"),
            "{edit}: {err:?}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(vault.join("work.md")).unwrap(),
        initial_work
    );

    // Legacy %o:off outside %sase: still works cleanly and leaves #agent_plan/blocks untouched.
    run_sase(&vault, "@work+open %o:off", false);
    let after_off = std::fs::read_to_string(vault.join("work.md")).unwrap();
    assert!(after_off.contains("- [ ] #task Open #off ^open"));
}

#[test]
fn multi_item_preview_uses_original_staged_snapshot_with_same_file_and_blocked_tasks(
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let day_rel = "2026/20261007.md";
    let initial_day =
        "## Pomodoros\n- [ ] (**0900-0950** [t:: 50m]) — FOCUS\n  - [[work#^blocked]]\n";
    let initial_work = concat!(
        "# Tasks\n",
        "- [ ] #task Other above ^other\n",
        "- [?] #task Blocked [dependsOn:: [[other#^dep]]] ^blocked\n",
        "\t- [Depends-On:: [[other#^dep]]]\n",
        "\t```sase\n",
        "\t#v0\n",
        "\t```\n",
    );
    let initial_other = "# Tasks\n- [ ] #task Prereq ^dep\n";
    let (vault, cfg) = setup_vault(
        &dir,
        &[
            ("work.md", initial_work),
            ("other.md", initial_other),
            (day_rel, initial_day),
        ],
    );
    let _env = base_env(&cfg, None);

    // Multi-item batch: unrelated same-file edit + edit 1 + edit 2 + new task.
    let draft = concat!(
        "@work+other Note shifting offsets\n\n",
        "@work+blocked %o:agent %sase: #v1\n\n",
        "@work+blocked %sase: #v2\n\n",
        "@work Trailing new task %sase: #new",
    );
    let (preview, _commit, committed) =
        preview_matches_commit(&vault, "work.md", draft);
    let pj = serde_json::to_value(&preview).unwrap();
    // Both blocked items on dry run report the ORIGINAL pre-edit state `#v0`!
    assert_eq!(pj["captures"][1]["existing_sase_block"]["text"], "#v0");
    assert_eq!(pj["captures"][2]["existing_sase_block"]["text"], "#v0");
    // The batch task_block diff for `^blocked` uses original `#v0` for before and `#v2` for final!
    let blocked_tb = pj["task_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tb| tb["block_id"] == "blocked")
        .expect("blocked task block");
    let tb_lines = blocked_tb["lines"].as_array().unwrap();
    assert!(
        tb_lines.iter().any(|r| {
            r["change"] == "changed"
                && r["before"] == "\t#v0"
                && r["text"] == "\t#v2"
        }),
        "{tb_lines:?}"
    );
    // Blocked lane `?`, `[dependsOn::]`, child `[Depends-On::]`, ledger, and other.md preserved!
    assert!(
        committed.contains(
            "- [?] #task Blocked #agent [dependsOn:: [[other#^dep]]] ^blocked"
        ),
        "{committed}"
    );
    assert!(committed.contains("\t- [Depends-On:: [[other#^dep]]]"));
    assert!(committed.contains("\t```sase\n\t#v2\n\t```"));
    assert!(committed.contains("Note shifting offsets"));
    assert_eq!(
        std::fs::read_to_string(vault.join(day_rel)).unwrap(),
        initial_day
    );
    assert_eq!(
        std::fs::read_to_string(vault.join("other.md")).unwrap(),
        initial_other
    );
}

#[test]
fn stale_file_at_preflight_refuses_and_rolls_back_and_signed_agent_refuses_with_or_without_trigger(
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let initial_work = "# Tasks\n- [ ] #task Work ^preview\n";
    let initial_other = "# Tasks\n- [ ] #task Other ^other\n";
    let (vault, cfg) = setup_vault(
        &dir,
        &[("work.md", initial_work), ("other.md", initial_other)],
    );

    // 1. Stale file at preflight (modified between planning and commit) refuses without touching other.md.
    {
        let _env = base_env(&cfg, None);
        let req = make_request(
            &vault,
            "@other Companion\n\n@work+preview %sase: #plan",
            false,
        );
        let mut batch = {
            let _scope = super::super::request_context::RequestScope::enter();
            plan_capture_batch_with_sase_blocks(&req, None).expect("plan batch")
        };
        let external = "# Tasks\n- [ ] #task Work ^preview\n- External edit!\n";
        std::fs::write(vault.join("work.md"), external)
            .expect("write stale external edit");
        let err =
            super::super::commit::commit_capture_batch(&mut batch, &vault)
                .expect_err("stale preimage refuses at commit preflight");
        assert_eq!(err.typed, Some(CaptureFailureKind::NoteChanged));
        assert!(err.message.contains("changed on disk"), "{err:?}");
        assert_eq!(
            std::fs::read_to_string(vault.join("work.md")).unwrap(),
            external
        );
        assert_eq!(
            std::fs::read_to_string(vault.join("other.md")).unwrap(),
            initial_other
        );
        // Restore work.md for rollback & agent checks below.
        std::fs::write(vault.join("work.md"), initial_work).unwrap();
    }

    // 2. Rename failure on second file rolls back earlier installed file cleanly;
    //    and a later planner refusal (sase_invalid) leaves all vault files untouched.
    {
        let _env = base_env(&cfg, None);
        super::super::commit::RENAME_FAIL_TARGET.with(|fail| {
            *fail.borrow_mut() = Some(vault.join("work.md"));
        });
        let rollback_err = run_sase_err(
            &vault,
            "@other Companion\n\n@work+preview %sase: #plan",
            false,
        );
        super::super::commit::RENAME_FAIL_TARGET
            .with(|fail| *fail.borrow_mut() = None);
        assert!(
            rollback_err
                .message
                .contains("rolled back earlier note writes"),
            "{rollback_err:?}"
        );
        assert_eq!(
            std::fs::read_to_string(vault.join("other.md")).unwrap(),
            initial_other
        );
        assert_eq!(
            std::fs::read_to_string(vault.join("work.md")).unwrap(),
            initial_work
        );

        std::fs::write(
            vault.join("work.md"),
            "# Tasks\n- [ ] #task Work ^preview\n- [ ] #task Bad ^bad\n\t```sase\n\tunclosed\n",
        )
        .unwrap();
        let later_refusal = run_sase_err(
            &vault,
            "@work+preview %o:agent %sase: #plan\n\n@work+bad %sase: #fix",
            false,
        );
        assert_eq!(later_refusal.code.as_deref(), Some("sase_invalid"));
        assert!(!std::fs::read_to_string(vault.join("work.md"))
            .unwrap()
            .contains("#agent"));
        std::fs::write(vault.join("work.md"), initial_work).unwrap();
    }

    // 3. Signed agent refuses BOTH with and without `%o:agent` trigger (on dry run & commit).
    {
        let with_existing_block = concat!(
            "# Tasks\n",
            "- [ ] #task Work ^preview\n",
            "- [ ] #task Armed ^armed\n",
            "\t```sase\n",
            "\t#old\n",
            "\t```\n",
        );
        std::fs::write(vault.join("work.md"), with_existing_block).unwrap();
        let _env = base_env(&cfg, Some("worker.42"));
        for draft in [
            "@work New inert %sase: #plan",
            "@work New armed %o:agent %sase: #plan",
            "@work+preview %sase: #plan",
            "@work+preview %o:agent %sase: #plan",
            "@work+preview\n```sase\n#plan\n```",
            "@work+preview\n```sase @apollo\n#plan\n```",
            "@work New inert\n```sase @apollo\n```",
            "@work+armed %sase: #plan",
            "@work+armed %sase!",
        ] {
            for dry_run in [true, false] {
                let err = run_sase_err(&vault, draft, dry_run);
                assert_eq!(
                    err.code.as_deref(),
                    Some(crate::native::agent_tags::AGENT_REQUEST_REFUSED),
                    "{draft} (dry_run={dry_run}): {err:?}"
                );
            }
        }
    }
}

#[test]
fn new_pomodoro_and_crlf_existing_edits_preserve_zone3_and_endings() {
    let dir = tempfile::tempdir().expect("tempdir");
    let day_rel = "2026/20261007.md";
    let initial_day =
        "## Pomodoros\r\n- [ ] (**0900-0950** [t:: 50m]) — FOCUS\r\n";
    let initial_work = "# Tasks\r\n- [ ] #task Existing ^ex\r\n";
    let (vault, cfg) =
        setup_vault(&dir, &[("work.md", initial_work), (day_rel, initial_day)]);
    let _env = base_env(&cfg, None);

    // New Pomodoro task with %sase: links today's Pomodoro and places recipe in Zone 4.
    let (_p, _c, after_pomo) = preview_matches_commit(
        &vault,
        "work.md",
        "@work:new-pomo Ship pomo %sase: #plan",
    );
    assert!(
        after_pomo.contains("- [*] #task Ship pomo [fresh:: 2026-10-07] [created_at:: 2026-10-07T13:40] [created::2026-10-07] ^new-pomo\r\n\t```sase\r\n\t#plan\r\n\t```"),
        "{after_pomo:?}"
    );

    // Existing CRLF task edit + %o:agent preserves CRLF line endings.
    run_sase(&vault, "@work+ex %o:agent %sase: +demo", false);
    let after_crlf = std::fs::read_to_string(vault.join("work.md")).unwrap();
    assert!(
        after_crlf.contains("- [*] #task Existing [fresh:: 2026-10-07] #agent ^ex\r\n\t```sase\r\n\t+demo\r\n\t```\r\n"),
        "{after_crlf:?}"
    );
}

#[test]
fn a_child_fence_writes_a_canonical_named_machine() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (vault, cfg) = setup_vault(&dir, &[("work.md", "# Tasks\n")]);
    let _env = base_env(&cfg, None);

    let (_preview, _commit, named) = preview_matches_commit(
        &vault,
        "work.md",
        "@work Named recipe\n```sase @Apollo\n#plan\n```",
    );
    assert!(
        named.contains("\t```sase @apollo\n\t#plan\n\t```"),
        "{named}"
    );

    run_sase(&vault, "@work Machine only\n```sase @apollo\n```", false);
    let after = std::fs::read_to_string(vault.join("work.md")).unwrap();
    assert!(after.contains("\t```sase @apollo\n\t```"), "{after:?}");

    let err = run_sase_err(
        &vault,
        "@work Bad opener\n```sase extra\n#plan\n```",
        true,
    );
    assert_eq!(err.code.as_deref(), Some("invalid_sase_opener"), "{err:?}");
}

#[test]
fn inline_machine_marker_readdresses_and_machine_clear_is_safe() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = concat!(
        "# Tasks\n",
        "- [ ] #task #agent Existing ^ex\n",
        "\t```sase @athena\n",
        "\t#plan\n",
        "\t```\n",
    );
    let (vault, cfg) = setup_vault(&dir, &[("work.md", work)]);
    std::fs::write(
        &cfg,
        concat!(
            "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
            "agents:\n",
            "  writer: athena\n",
            "  machines:\n",
            "    - name: athena\n      label: home\n      color: blue\n",
            "    - name: apollo\n      label: rendezvous\n      color: orange\n",
        ),
    )
    .expect("write machine config");
    let _env = base_env(&cfg, None);

    let preview = run_sase(&vault, "@work+ex %sase:apollo", true);
    let preview_json = serde_json::to_value(&preview).unwrap();
    assert_eq!(preview_json["machine"], "apollo", "{preview_json}");
    assert_eq!(
        preview_json["existing_sase_block"]["machine"], "athena",
        "{preview_json}"
    );

    let (_preview, _commit, after) =
        preview_matches_commit(&vault, "work.md", "@work+ex %sase:apollo");
    assert!(
        after.contains("\t```sase @apollo\n\t#plan\n\t```"),
        "re-addressing keeps the recipe: {after:?}"
    );

    let before_clear = std::fs::read_to_string(vault.join("work.md")).unwrap();
    let error = run_sase_err(&vault, "@work+ex %sase!", false);
    assert_eq!(
        error.code.as_deref(),
        Some("sase_machine_clear_would_unroute"),
        "{error:?}"
    );
    assert_eq!(
        std::fs::read_to_string(vault.join("work.md")).unwrap(),
        before_clear,
        "a refused clear never rewrites the task"
    );

    let (preview, _commit, after_new) = preview_matches_commit(
        &vault,
        "work.md",
        "@work^new New task #agent %sase:apollo",
    );
    let preview_json = serde_json::to_value(preview).unwrap();
    assert_eq!(preview_json["machine"], "apollo", "{preview_json}");
    assert!(
        after_new.contains("\t```sase @apollo\n\t```"),
        "machine-only new task keeps the default empty recipe: {after_new:?}"
    );
}

#[test]
fn an_old_machine_name_routes_like_the_name_of_its_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = concat!(
        "# Tasks\n",
        "- [ ] #task #agent Default ^home\n",
        "\t```sase @server\n",
        "\t#plan\n",
        "\t```\n",
        "- [ ] #task #agent Laptop ^away\n",
        "\t```sase @mac\n",
        "\t#plan\n",
        "\t```\n",
    );
    let (vault, cfg) = setup_vault(&dir, &[("work.md", work)]);
    std::fs::write(
        &cfg,
        concat!(
            "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
            "agents:\n",
            "  writer: athena\n",
            "  machines:\n",
            "    - {name: athena, hosts: [server], label: home, color: blue}\n",
            "    - {name: hypnos, hosts: [mac], label: MacBook, color: green}\n",
        ),
    )
    .expect("write machine config");
    let _env = base_env(&cfg, None);

    // A new recipe leaves the opener as somebody wrote it.
    let (_, _, after) =
        preview_matches_commit(&vault, "work.md", "@work+away %sase: #fix");
    assert!(after.contains("\t```sase @mac\n\t#fix\n\t```"), "{after:?}");
    // The laptop is not the default, so its recipe may not go.
    let error = run_sase_err(&vault, "@work+away %sase!", false);
    assert_eq!(
        error.code.as_deref(),
        Some("sase_machine_clear_would_unroute"),
        "{error:?}"
    );
    // The default machine under its old name still is the default.
    let (_, _, after) =
        preview_matches_commit(&vault, "work.md", "@work+home %sase!");
    assert!(!after.contains("@server"), "{after:?}");

    let (preview, _, after) = preview_matches_commit(
        &vault,
        "work.md",
        "@work^new New task #agent %sase:mac #plan",
    );
    let preview = serde_json::to_value(preview).unwrap();
    assert_eq!(preview["machine"], "hypnos", "{preview}");
    assert!(after.contains("\t```sase @hypnos\n\t#plan\n"), "{after:?}");
}

#[test]
fn recipe_line_matches_inline_recipe_across_dry_run_and_written_bytes() {
    const CONFIG: &str = concat!(
        "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
        "agents:\n",
        "  writer: athena\n",
        "  machines:\n",
        "    - name: athena\n      label: home\n      color: blue\n",
        "    - name: apollo\n      label: rendezvous\n      color: orange\n",
    );
    const INITIAL_WORK: &str = concat!(
        "# Tasks\n",
        "- [ ] #task Existing plain ^plain\n",
        "- [ ] #task #agent Existing recipe ^ex\n",
        "\t```sase @athena\n",
        "\t#old\n",
        "\t```\n",
    );

    // Each pair is (label, inline_draft, recipe_line_draft). Dry-run JSON and
    // committed file bytes must match identically.
    let pairs = [
        (
            "new task",
            "@work^t1 Ship parser %o:agent %sase: #plan",
            "@work^t1 Ship parser %o:agent\n  %sase: #plan",
        ),
        (
            "new task with notes, req, drawer",
            "@work^t2 Ship parser %o:agent %sase: #plan\n- note one\n- [ ] req one\n- **NOTES**\n  - detail",
            "@work^t2 Ship parser %o:agent\n- note one\n  %sase: #plan\n- [ ] req one\n- **NOTES**\n  - detail",
        ),
        (
            "existing task set",
            "@work+plain %sase: #plan",
            "@work+plain\n  %sase: #plan",
        ),
        (
            "existing task replace",
            "@work+ex %sase: #new",
            "@work+ex\n  %sase: #new",
        ),
        (
            "existing task same-line note with recipe",
            "Follow up @work+plain %sase: #plan",
            "Follow up @work+plain\n  %sase: #plan",
        ),
        (
            "existing task clear",
            "@work+ex %sase!",
            "@work+ex\n  %sase!",
        ),
        (
            "named machine on new task",
            "@work^t3 Ship parser %o:agent %sase:apollo #plan",
            "@work^t3 Ship parser %o:agent\n  %sase:apollo #plan",
        ),
        (
            "machine alone on new task",
            "@work^t4 Ship parser %o:agent %sase:apollo",
            "@work^t4 Ship parser %o:agent\n  %sase:apollo",
        ),
        (
            "machine alone on existing task",
            "@work+ex %sase:apollo",
            "@work+ex\n  %sase:apollo",
        ),
        (
            "route list with several tasks",
            "@work\n- First ^l1 %o:agent %sase: #one\n  - note a\n- Second ^l2 %o:agent %sase:apollo #two\n  - [ ] req b",
            "@work\n- First ^l1 %o:agent\n  %sase: #one\n  - note a\n- Second ^l2 %o:agent\n  - [ ] req b\n  %sase:apollo #two",
        ),
    ];

    for (label, inline_raw, own_line_raw) in pairs {
        let run_case = |raw: &str| {
            let dir = tempfile::tempdir().expect("tempdir");
            let (vault, cfg) = setup_vault(&dir, &[("work.md", INITIAL_WORK)]);
            std::fs::write(&cfg, CONFIG).expect("write config");
            let _env = base_env(&cfg, None);
            let scrub = |value: serde_json::Value| -> serde_json::Value {
                let s = serde_json::to_string(&value)
                    .unwrap()
                    .replace(&dir.path().display().to_string(), "<TMP>");
                serde_json::from_str(&s).unwrap()
            };
            let dry = scrub(
                serde_json::to_value(run_sase(&vault, raw, true)).unwrap(),
            );
            let commit = scrub(
                serde_json::to_value(run_sase(&vault, raw, false)).unwrap(),
            );
            let written =
                std::fs::read_to_string(vault.join("work.md")).unwrap();
            (dry, commit, written)
        };
        let (inline_dry, inline_commit, inline_written) = run_case(inline_raw);
        let (own_dry, own_commit, own_written) = run_case(own_line_raw);
        assert_eq!(own_written, inline_written, "{label}: written bytes");
        assert_eq!(own_dry, inline_dry, "{label}: dry-run JSON");
        assert_eq!(own_commit, inline_commit, "{label}: commit JSON");
    }

    // Unknown machine and empty recipe behave identically on inline vs own line.
    let dir = tempfile::tempdir().expect("tempdir");
    let (vault, cfg) = setup_vault(&dir, &[("work.md", INITIAL_WORK)]);
    std::fs::write(&cfg, CONFIG).expect("write config");
    let _env = base_env(&cfg, None);

    let unknown_inline =
        run_sase_err(&vault, "@work^u1 Task %o:agent %sase:bogus #plan", false);
    let unknown_own = run_sase_err(
        &vault,
        "@work^u1 Task %o:agent\n  %sase:bogus #plan",
        false,
    );
    assert_eq!(unknown_own.code, unknown_inline.code);
    assert_eq!(unknown_own.message, unknown_inline.message);

    let empty_dry_inline =
        serde_json::to_value(run_sase(&vault, "@work+ex %sase:", true))
            .unwrap();
    let empty_dry_own =
        serde_json::to_value(run_sase(&vault, "@work+ex\n  %sase:", true))
            .unwrap();
    assert_eq!(empty_dry_own, empty_dry_inline);

    let empty_err_inline = run_sase_err(&vault, "@work+ex %sase:", false);
    let empty_err_own = run_sase_err(&vault, "@work+ex\n  %sase:", false);
    assert_eq!(empty_err_own.code, empty_err_inline.code);
    assert_eq!(empty_err_own.message, empty_err_inline.message);
}

#[test]
fn planning_again_keeps_the_capacity_snapshot_for_this_request_only() {
    let dir = tempfile::tempdir().unwrap();
    let (vault, cfg) = setup_vault(&dir, &[("work.md", "# Tasks\n")]);
    std::fs::write(
        &cfg,
        concat!(
            "timezone: UTC\nagents:\n  writer: athena\n  capacity_pacing: true\n  machines:\n",
            "    - {name: athena, label: home, color: blue}\n",
            "    - {name: apollo, label: server, color: orange}\n",
        ),
    )
    .unwrap();
    let _env = base_env(&cfg, None);
    let cache = crate::native::agents::capacity::cache::cache_dir();
    std::fs::create_dir_all(&cache).unwrap();
    let path = cache.join("capacity.json");
    std::fs::write(
        &path,
        serde_json::json!({
            "cache_version": 1, "machines": [{
                "name": "apollo", "gateway_url": null,
                "last_good": {
                    "as_of": "2026-10-07T13:39:40Z", "state": "ok", "limit": 4,
                    "used": 1, "free": 3, "room": 3, "queued": 0, "warnings": []
                }
            }]
        })
        .to_string(),
    )
    .unwrap();
    let request = make_request(&vault, "@work Fix %sase:auto", true);
    let plan = || {
        let batch =
            plan_capture_batch_with_sase_blocks(&request, None).unwrap();
        serde_json::to_value(&batch.items[0].result).unwrap()
    };
    {
        let _scope = super::super::request_context::RequestScope::enter();
        let first = plan();
        assert_eq!(first["machine"], "apollo");
        std::fs::remove_file(path).unwrap();
        let second = plan();
        assert_eq!(second["machine"], first["machine"]);
        assert_eq!(second["machine_pick"], first["machine_pick"]);
    }
    let next = plan();
    assert_eq!(next["machine"], "athena");
    assert_eq!(next["machine_pick"]["reason"], "unchecked");
}
