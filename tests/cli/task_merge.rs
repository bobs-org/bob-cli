//! CLI coverage for `bob task merge` and `bob task move -t`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use sha2::{Digest, Sha256};

use crate::support::*;

fn configured(
    temp: &TempDir,
    vault: &Path,
    args: &[&str],
    day: Option<&Path>,
) -> Command {
    let home = temp.path().join("home");
    fs::create_dir_all(&home).expect("create isolated home");
    let mut command = bob_command();
    command.args(["task"]).args(args);
    command
        .env("BOB_DIR", vault)
        .env("HOME", home)
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .env("NO_COLOR", "1");
    if let Some(day) = day {
        command.env("BOB_DAY_FILE", day);
    }
    command
}

fn merge_vault(temp: &TempDir) -> PathBuf {
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("inbox.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Bench task ^bench\n\t- Try pgbench at 10k TPS\n",
    );
    write_file(
        &vault.join("db.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Upgrade Postgres ^upgrade\n\t- FUTURE WORK\n\t\t- Try logical replication\n",
    );
    write_file(
        &vault.join("dev.md"),
        "---\ntype: [[area]]\n---\n\n## Future Work\n\n- existing note\n\n## Tasks\n\n- [ ] #task Dev task ^devtask\n",
    );
    vault
}

fn run_merge(
    temp: &TempDir,
    vault: &Path,
    args: &[&str],
    day: Option<&Path>,
) -> Output {
    let mut full = vec!["merge"];
    full.extend_from_slice(args);
    configured(temp, vault, &full, day)
        .output()
        .unwrap_or_else(|error| panic!("run bob task merge {args:?}: {error}"))
}

fn run_move_t(temp: &TempDir, vault: &Path, args: &[&str]) -> Output {
    let mut full = vec!["move"];
    full.extend_from_slice(args);
    configured(temp, vault, &full, None)
        .output()
        .unwrap_or_else(|error| panic!("run bob task move {args:?}: {error}"))
}

fn parse_json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("parse command JSON: {error}\n{}", format_output(output))
    })
}

fn reconcile_dry(vault: &Path, day: &Path) -> serde_json::Value {
    let output = bob_command()
        .args([
            "task",
            "reconcile",
            "--format",
            "json",
            "-r",
            "0",
            "--dry-run",
        ])
        .arg("--bob-dir")
        .arg(vault)
        .env("BOB_DAY_FILE", day)
        .output()
        .expect("run reconcile dry-run");
    assert_exit(&output, 0);
    parse_json(&output)
}

fn assert_reconcile_no_changes(result: &serde_json::Value) {
    for key in [
        "dependency_projection_updates",
        "adopted_dependency_lines",
        "healed_dependency_links",
        "canonicalized_dependency_lines",
        "blocks_line_updates",
    ] {
        assert_eq!(
            result[key].as_array().map(Vec::len),
            Some(0),
            "reconcile should not plan {key}: {result}"
        );
    }
    let dropped = result["dependency_warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|warning| warning["kind"] == "dependency_field_ids_dropped");
    assert!(
        !dropped,
        "reconcile should not warn dependency_field_ids_dropped: {result}"
    );
}

fn assert_exit(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        format_output(output)
    );
}

#[test]
fn merge_into_task_reports_canonical_human_and_json() {
    let temp = TempDir::new("bob-task-merge-task");
    let vault = merge_vault(&temp);
    let output =
        run_merge(&temp, &vault, &["-i", "db:upgrade", "inbox:bench"], None);
    assert_exit(&output, 0);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(stdout.contains("⤵"), "{stdout}");
    assert!(stdout.contains("Upgrade Postgres"), "{stdout}");
    assert!(stdout.contains("Bench task"), "{stdout}");
    assert!(stdout.contains("1 note copied"), "{stdout}");

    let json_output = run_merge(
        &temp,
        &vault,
        &["-o", "-f", "json", "-i", "db:upgrade", "inbox:bench"],
        None,
    );
    // Second run sees the already-merged tombstone and reports unchanged.
    assert_exit(&json_output, 0);
    let json = parse_json(&json_output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["merges"][0]["outcome"], "unchanged");
}

#[test]
fn merge_into_task_writes_payload_and_retires_source() {
    let temp = TempDir::new("bob-task-merge-write");
    let vault = merge_vault(&temp);
    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-i", "db:upgrade", "inbox:bench"],
        None,
    );
    assert_exit(&output, 0);
    let target = fs::read_to_string(vault.join("db.md")).expect("read db");
    assert!(target.contains("Bench task"), "{target}");
    assert!(target.contains("Try pgbench"), "{target}");
    let source =
        fs::read_to_string(vault.join("inbox.md")).expect("read inbox");
    assert!(source.contains("[-]"), "{source}");
    assert!(source.contains("merged into"), "{source}");
    assert!(
        source.contains("Try pgbench"),
        "S keeps the original note: {source}"
    );
}

#[test]
fn merge_into_task_adopts_sase_recipe_without_copying_it_under_the_req() {
    let temp = TempDir::new("bob-task-merge-sase-adoption");
    let vault = merge_vault(&temp);
    write_file(
        &vault.join("inbox.md"),
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [ ] #task Bench task ^bench\n",
            "\t```sase\n",
            "\t#plan\n",
            "\t```\n",
            "\t- Source note\n",
        ),
    );
    write_file(
        &vault.join("db.md"),
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [ ] #task Upgrade Postgres ^upgrade\n",
            "\t- 🪢 **LINKS:** [[other#^task]]\n",
            "\t- [ ] Existing requirement\n",
        ),
    );

    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-f", "json", "-i", "db:upgrade", "inbox:bench"],
        None,
    );
    assert_exit(&output, 0);
    let target = fs::read_to_string(vault.join("db.md")).expect("read target");
    let link = target.find("LINKS:").expect("link");
    let recipe = target.find("\t```sase\n\t#plan\n\t```\n").expect("recipe");
    let old_req = target.find("Existing requirement").expect("old req");
    let copied_req = target.find("- [ ] Bench task").expect("new req");
    assert!(
        link < recipe && recipe < old_req && old_req < copied_req,
        "{target}"
    );
    assert_eq!(target.matches("```sase").count(), 1, "{target}");
    assert_eq!(target.matches("#plan").count(), 1, "{target}");
    assert!(target.contains("Source note"), "{target}");
    let source =
        fs::read_to_string(vault.join("inbox.md")).expect("read source");
    assert!(source.contains("[-] #task Bench task"), "{source}");
    assert!(
        source.contains("#plan"),
        "source history lost recipe: {source}"
    );
}

#[test]
fn merge_into_req_owning_task_leaves_task_tidy_with_no_changes() {
    let temp = TempDir::new("bob-task-merge-req-owner");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("src.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task New requirement ^src\n\t- Source note\n",
    );
    write_file(
        &vault.join("dest.md"),
        concat!(
            "---\n",
            "type: [[area]]\n",
            "---\n\n",
            "## Tasks\n\n",
            "- [ ] #task Target ^target\n",
            "\t- [ ] Existing requirement\n",
            "\t- **Notes**\n",
            "\t\t- Existing note\n",
        ),
    );
    let merged = configured(
        &temp,
        &vault,
        &["merge", "-o", "-f", "json", "-i", "dest:target", "src:src"],
        None,
    )
    .env("BOB_NOW", "2026-12-14 19:42:10")
    .output()
    .expect("run bob task merge");
    assert_exit(&merged, 0);
    let dest = fs::read_to_string(vault.join("dest.md")).expect("read dest");
    // The new requirement head records the merge minute (the target has no
    // birth minute); the copied note stays as written, and tidy accepts it.
    assert!(
        dest.contains(
            "\t- [ ] New requirement [created_at:: 2026-12-14T19:42]\n\t\t- Source note\n"
        ),
        "{dest}"
    );

    let tidy = configured(&temp, &vault, &["tidy", "-f", "json"], None)
        .output()
        .expect("run task tidy");
    assert_exit(&tidy, 0);
    let tidy_json = parse_json(&tidy);
    assert_eq!(tidy_json["changes"], serde_json::json!([]), "{tidy_json}");
    assert_eq!(tidy_json["counts"]["moves"], 0, "{tidy_json}");
}

#[test]
fn merge_into_drawer_uses_existing_drawer() {
    let temp = TempDir::new("bob-task-merge-drawer");
    let vault = merge_vault(&temp);
    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-i", "db:upgrade", "-D", "FUTURE WORK", "inbox:bench"],
        None,
    );
    assert_exit(&output, 0);
    let target = fs::read_to_string(vault.join("db.md")).expect("read db");
    assert!(target.contains("Bench task"), "{target}");
    assert!(target.contains("FUTURE WORK"), "{target}");
    let json_output = run_merge(
        &temp,
        &vault,
        &[
            "-o",
            "-f",
            "json",
            "-i",
            "db:upgrade",
            "-D",
            "FUTURE WORK",
            "inbox:other-missing",
        ],
        None,
    );
    assert_exit(&json_output, 1);
}

#[test]
fn merge_into_created_drawer() {
    let temp = TempDir::new("bob-task-merge-new-drawer");
    let vault = merge_vault(&temp);
    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-i", "db:upgrade", "-D", "RESEARCH", "inbox:bench"],
        None,
    );
    assert_exit(&output, 0);
    let target = fs::read_to_string(vault.join("db.md")).expect("read db");
    assert!(target.contains("RESEARCH"), "{target}");
    assert!(target.contains("Bench task"), "{target}");
}

#[test]
fn merge_into_section_and_created_section() {
    let temp = TempDir::new("bob-task-merge-section");
    let vault = merge_vault(&temp);
    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-i", "dev", "-s", "Future Work", "inbox:bench"],
        None,
    );
    assert_exit(&output, 0);
    let target = fs::read_to_string(vault.join("dev.md")).expect("read dev");
    assert!(target.contains("Bench task"), "{target}");

    let temp = TempDir::new("bob-task-merge-new-section");
    let vault = merge_vault(&temp);
    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-i", "dev", "-s", "Someday", "inbox:bench"],
        None,
    );
    assert_exit(&output, 0);
    let target = fs::read_to_string(vault.join("dev.md")).expect("read dev");
    assert!(target.contains("## Someday"), "{target}");
    assert!(target.contains("Bench task"), "{target}");
}

#[test]
fn merge_into_prj_h2_drawer() {
    let temp = TempDir::new("bob-task-merge-prj");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("inbox.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Bench task ^bench\n",
    );
    write_file(
        &vault.join("proj.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n## Tasks\n\n- [ ] #task Project work ^prj\n",
    );
    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-i", "proj:prj", "-D", "Plans", "inbox:bench"],
        None,
    );
    assert_exit(&output, 0);
    let target = fs::read_to_string(vault.join("proj.md")).expect("read proj");
    assert!(target.contains("Bench task"), "{target}");
}

#[test]
fn merge_teaching_refusals_have_stable_codes() {
    let temp = TempDir::new("bob-task-merge-teaching");
    let vault = merge_vault(&temp);
    let output = run_merge(
        &temp,
        &vault,
        &["-f", "json", "-i", "dev", "inbox:bench"],
        None,
    );
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["error"]["code"], "merge_into_note_without_section");

    let output = run_move_t(
        &temp,
        &vault,
        &["-f", "json", "-t", "db:upgrade", "inbox:bench"],
    );
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["error"]["code"], "move_to_task");
}

#[test]
fn merge_operational_refusals_refuse_the_whole_operation() {
    let temp = TempDir::new("bob-task-merge-refusals");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("src.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [-] #task Closed source ^src\n\n- [ ] #task Open parent ^parent\n\t- [ ] #task Nested child ^child\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [-] #task Closed target ^dst\n\n- [ ] #task Live target ^live\n",
    );
    let before_src =
        fs::read_to_string(vault.join("src.md")).expect("read src");
    let before_dest =
        fs::read_to_string(vault.join("dest.md")).expect("read dest");

    for args in [
        vec!["-f", "json", "-i", "dest:live", "src:src"],
        vec!["-f", "json", "-i", "dest:dst", "src:parent"],
        vec!["-f", "json", "-i", "dest:live", "src:parent"],
        vec!["-f", "json", "-i", "src:child", "src:parent"],
    ] {
        let output = run_merge(&temp, &vault, &args, None);
        assert_exit(&output, 1);
        let json = parse_json(&output);
        assert!(json["error"]["code"].is_string(), "{json}");
    }
    assert_eq!(
        fs::read_to_string(vault.join("src.md")).expect("read src"),
        before_src
    );
    assert_eq!(
        fs::read_to_string(vault.join("dest.md")).expect("read dest"),
        before_dest
    );
}

#[test]
fn merge_section_with_dependents_is_refused() {
    let temp = TempDir::new("bob-task-merge-section-dep");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("src.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Source ^src\n",
    );
    write_file(
        &vault.join("dep.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Dependent ^dep\n\t- ⛓️ **DEPENDS ON:** [[src#^src]]\n",
    );
    write_file(
        &vault.join("dev.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Dev ^dev\n",
    );
    let output = run_merge(
        &temp,
        &vault,
        &[
            "-f",
            "json",
            "-o",
            "-i",
            "dev",
            "-s",
            "Future Work",
            "src:src",
        ],
        None,
    );
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["error"]["code"], "merge_section_has_dependents");
}

#[test]
fn merge_pull_in_pick_links_the_target() {
    let temp = TempDir::new("bob-task-merge-pullin");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("inbox.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Bench task ^bench\n",
    );
    write_file(
        &vault.join("db.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Upgrade Postgres ^upgrade\n",
    );
    let day = vault.join("daily/2026-11-03.md");
    write_file(
        &day,
        "## Pomodoros\n- [ ] () — BUILD\n\t- [[inbox#^bench]]\n",
    );
    let output = run_merge(
        &temp,
        &vault,
        &[
            "-o",
            "-f",
            "json",
            "-p",
            "1",
            "-i",
            "db:upgrade",
            "inbox:bench",
        ],
        Some(&day),
    );
    assert_exit(&output, 0);
    let json = parse_json(&output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["pull_in"]["picked_count"], 1);
    let day_text = fs::read_to_string(&day).expect("read day");
    assert!(day_text.contains("db#^upgrade"), "{day_text}");
}

#[test]
fn merge_unpicked_offer_prints_a_capture_hint() {
    let temp = TempDir::new("bob-task-merge-hint");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("inbox.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Bench task ^bench\n",
    );
    write_file(
        &vault.join("db.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Upgrade Postgres ^upgrade\n",
    );
    let day = vault.join("daily/2026-11-03.md");
    write_file(
        &day,
        "## Pomodoros\n- [ ] () — BUILD\n\t- [[inbox#^bench]]\n",
    );
    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-i", "db:upgrade", "inbox:bench"],
        Some(&day),
    );
    assert_exit(&output, 0);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(stdout.contains("bob capture"), "{stdout}");
}

#[test]
fn merge_rerun_is_unchanged_with_no_commit() {
    let temp = TempDir::new("bob-task-merge-rerun");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("inbox.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Bench task ^bench\n",
    );
    write_file(
        &vault.join("db.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Upgrade Postgres ^upgrade\n",
    );
    git_in(&vault, ["init"]);
    configure_test_git_identity(&vault);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-m", "seed"]);
    let first = run_merge(
        &temp,
        &vault,
        &["-o", "-i", "db:upgrade", "inbox:bench"],
        None,
    );
    assert_exit(&first, 0);
    let count = |output: Output| {
        String::from_utf8_lossy(&output.stdout).lines().count()
    };
    let _ = count;
    let log = git_in(&vault, ["rev-list", "--count", "HEAD"]);
    let before = String::from_utf8_lossy(&log.stdout).trim().to_string();
    let second = run_merge(
        &temp,
        &vault,
        &["-o", "-f", "json", "-i", "db:upgrade", "inbox:bench"],
        None,
    );
    assert_exit(&second, 0);
    let json = parse_json(&second);
    assert_eq!(json["merges"][0]["outcome"], "unchanged");
    let log = git_in(&vault, ["rev-list", "--count", "HEAD"]);
    let after = String::from_utf8_lossy(&log.stdout).trim().to_string();
    assert_eq!(before, after);
}

#[test]
fn merge_dry_run_matches_live_except_for_writes() {
    let temp = TempDir::new("bob-task-merge-parity");
    let vault = merge_vault(&temp);
    let dry = run_merge(
        &temp,
        &vault,
        &["-f", "json", "-d", "-i", "db:upgrade", "inbox:bench"],
        None,
    );
    assert_exit(&dry, 0);
    let dry_json = parse_json(&dry);
    assert_eq!(dry_json["dry_run"], true);
    assert!(!fs::read_to_string(vault.join("inbox.md"))
        .expect("read inbox")
        .contains("[-]"));
    let live = run_merge(
        &temp,
        &vault,
        &["-o", "-f", "json", "-i", "db:upgrade", "inbox:bench"],
        None,
    );
    assert_exit(&live, 0);
    let live_json = parse_json(&live);
    assert_eq!(live_json["dry_run"], false);
    assert_eq!(dry_json["merges"], live_json["merges"]);
}

#[test]
fn move_t_moves_many_tasks_in_typed_order() {
    let temp = TempDir::new("bob-task-move-t");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("a.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Alpha ^a\n",
    );
    write_file(
        &vault.join("b.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Bravo ^b\n",
    );
    write_file(
        &vault.join("db.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n",
    );
    let output = run_move_t(
        &temp,
        &vault,
        &["-o", "-f", "json", "-t", "db", "b:b", "a:a"],
    );
    assert_exit(&output, 0);
    let json = parse_json(&output);
    assert_eq!(json["ok"], true);
    assert_eq!(json["moves"].as_array().map(Vec::len), Some(2));
    let target = fs::read_to_string(vault.join("db.md")).expect("read db");
    let alpha = target.find("Alpha").expect("alpha moved");
    let bravo = target.find("Bravo").expect("bravo moved");
    assert!(bravo < alpha, "typed order kept: {target}");
}

#[test]
fn move_t_same_note_is_refused() {
    let temp = TempDir::new("bob-task-move-t-same");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("db.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Alpha ^a\n",
    );
    let output =
        run_move_t(&temp, &vault, &["-o", "-f", "json", "-t", "db", "db:a"]);
    assert_exit(&output, 1);
    let json = parse_json(&output);
    assert_eq!(json["error"]["code"], "move_same_note");
}

#[test]
fn merge_records_carry_status_names_target_and_titled_consequences() {
    let temp = TempDir::new("bob-task-merge-records");
    let vault = temp.path().join("vault");
    crate::support::write_toggle_task_settings(&vault);
    write_file(
        &vault.join("inbox.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [*] #task Source task ^src\n\t- ⛓️ **DEPENDS ON:** [[#^pre]]\n- [ ] #task Prereq task ^pre\n- [ ] #task Dependent task ^dep\n\t- ⛓️ **DEPENDS ON:** [[#^src]]\n- [ ] #task Successor task ^succ\n\t- 🪢 **LINKS:** starts after [[#^src]]\n",
    );
    write_file(
        &vault.join("db.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Target task ^tgt\n",
    );
    let day = vault.join("day.md");
    write_file(
        &day,
        "## Pomodoros\n\n- [ ] () — BUILD\n  - [[inbox#^src]]\n- [ ] () — ADMIN\n  - [[inbox#^src]]\n",
    );
    let config = temp.path().join("config.yml");
    write_file(&config, "relations:\n  successor_labels: [starts after]\n");
    let mut human_command = configured(
        &temp,
        &vault,
        &["merge", "-o", "-d", "-i", "db:tgt", "inbox:src"],
        Some(&day),
    );
    human_command.env("BOB_CONFIG_FILE", &config);
    let human_output = human_command.output().expect("run merge human");
    assert_exit(&human_output, 0);
    let human = String::from_utf8_lossy(&human_output.stdout).into_owned();
    assert!(
        human.contains("⛓ “Dependent task” now waits on “Target task”"),
        "{human}"
    );
    assert!(human.contains("Prereq task"), "{human}");
    assert!(
        human.contains("Successor task") || human.contains("start after"),
        "{human}"
    );
    assert!(!human.contains("inbox.md#^"), "{human}");

    let mut command = configured(
        &temp,
        &vault,
        &["merge", "-o", "-f", "json", "-i", "db:tgt", "inbox:src"],
        Some(&day),
    );
    command.env("BOB_CONFIG_FILE", &config);
    let output = command.output().expect("run merge records");
    assert_exit(&output, 0);
    let json = parse_json(&output);
    let record = &json["merges"][0];
    assert_eq!(record["outcome"], "merged");
    assert_eq!(record["previous_status"], "*");
    assert_eq!(record["previous_status_name"], "Next");
    assert_eq!(record["status_symbol"], "-");
    assert_eq!(record["status_name"], "Canceled");
    let target = &record["target"];
    assert_eq!(target["kind"], "task");
    assert!(target["line"].as_u64().unwrap_or(0) > 0, "{target}");
    assert_eq!(target["created"], false);
    assert_eq!(target["status_symbol"], " ");
    assert_eq!(target["status_name"], "Ready");
    let consequences = record["consequences"]
        .as_array()
        .expect("consequences array");
    let kinds: Vec<&str> = consequences
        .iter()
        .map(|row| row["kind"].as_str().unwrap_or(""))
        .collect();
    assert!(kinds.contains(&"dependent"), "{kinds:?}");
    assert!(kinds.contains(&"prerequisite_left"), "{kinds:?}");
    assert!(kinds.contains(&"successor_orphaned"), "{kinds:?}");
    assert!(kinds.contains(&"link_pruned"), "{kinds:?}");
    let dependent = consequences
        .iter()
        .find(|row| row["kind"] == "dependent")
        .expect("dependent consequence");
    assert_eq!(dependent["tone"], "info");
    assert!(
        dependent["text"]
            .as_str()
            .unwrap_or("")
            .contains("Dependent task"),
        "{dependent}"
    );
    assert!(
        dependent["text"]
            .as_str()
            .unwrap_or("")
            .contains("Target task"),
        "{dependent}"
    );
    assert!(
        !dependent["text"]
            .as_str()
            .unwrap_or("")
            .contains("inbox.md#^"),
        "titles not keys: {dependent}"
    );
    let prereq = consequences
        .iter()
        .find(|row| row["kind"] == "prerequisite_left")
        .expect("prerequisite consequence");
    assert_eq!(prereq["tone"], "warning");
    assert!(
        prereq["text"]
            .as_str()
            .unwrap_or("")
            .contains("Prereq task"),
        "{prereq}"
    );
    assert!(
        prereq["text"].as_str().unwrap_or("").contains("&inbox:pre"),
        "{prereq}"
    );
    let successor = consequences
        .iter()
        .find(|row| row["kind"] == "successor_orphaned")
        .expect("successor consequence");
    assert_eq!(successor["tone"], "warning");
    assert!(
        successor["text"]
            .as_str()
            .unwrap_or("")
            .contains("Source task"),
        "{successor}"
    );
    let pruned: Vec<&serde_json::Value> = consequences
        .iter()
        .filter(|row| row["kind"] == "link_pruned")
        .collect();
    assert_eq!(pruned.len(), 2, "{consequences:?}");
    assert!(
        pruned
            .iter()
            .any(|row| row["text"].as_str().unwrap_or("").contains("BUILD")),
        "{pruned:?}"
    );
    assert!(
        pruned
            .iter()
            .any(|row| row["text"].as_str().unwrap_or("").contains("ADMIN")),
        "{pruned:?}"
    );
    let message = record["message"].as_str().unwrap_or("");
    assert!(message.starts_with("⊘ Source task"), "{message}");
    assert!(message.contains("Next → Cancelled"), "{message}");

    let drawer_json = run_merge(
        &temp,
        &vault,
        &[
            "-o",
            "-f",
            "json",
            "-i",
            "db:tgt",
            "-D",
            "RESEARCH",
            "inbox:pre",
        ],
        Some(&day),
    );
    assert_exit(&drawer_json, 0);
    let drawer_parsed = parse_json(&drawer_json);
    let drawer_record = &drawer_parsed["merges"][0];
    assert_eq!(
        drawer_record["target"]["created"], true,
        "drawer merge JSON: {drawer_parsed}"
    );
    assert_eq!(drawer_record["target"]["kind"], "drawer");

    let section_json = run_merge(
        &temp,
        &vault,
        &[
            "-o",
            "-f",
            "json",
            "-i",
            "db",
            "-s",
            "New Section",
            "inbox:dep",
        ],
        Some(&day),
    );
    assert_exit(&section_json, 0);
    let section_record = &parse_json(&section_json)["merges"][0];
    assert_eq!(section_record["target"]["created"], true);
    assert_eq!(section_record["target"]["kind"], "section");
    assert!(section_record["target"]["line"].as_u64().unwrap_or(0) > 0);
}

#[test]
fn merge_into_bare_id_destination_is_reconcile_noop() {
    let temp = TempDir::new("bob-task-merge-bare-id");
    let vault = temp.path().join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("src.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Source [id:: src] ^src\n",
    );
    write_file(
        &vault.join("dest.md"),
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Target [id:: graphql] ^dst\n",
    );
    write_file(
        &vault.join("dep.md"),
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [?] #task Dependent [id:: dep] [dependsOn:: src] ^dep\n",
            "\t- ⛓️ **DEPENDS ON:** [[src#^src]]\n",
        ),
    );
    let day = vault.join("day.md");
    write_file(&day, "## Pomodoros\n- [ ] Unrelated placeholder\n");

    let output = run_merge(
        &temp,
        &vault,
        &["-o", "-f", "json", "-i", "dest:dst", "src:src"],
        Some(&day),
    );
    assert_exit(&output, 0);
    let dependent =
        fs::read_to_string(vault.join("dep.md")).expect("read dependent");
    assert!(
        dependent.contains("[dependsOn:: graphql]"),
        "D keeps the destination's existing id:\n{dependent}"
    );
    assert!(
        !dependent.contains("dest__dst"),
        "D must not synthesize the destination's canonical id:\n{dependent}"
    );
    assert_reconcile_no_changes(&reconcile_dry(&vault, &day));
}

/// One merge run samples one clock: the retired source gains
/// `[closed_at::]` beside its `[cancelled::]`, the same minute as a Cancel
/// Log provenance entry. Recurring and closed sources are refused and
/// write nothing, as before.
#[test]
fn merge_stamps_the_retired_source_with_the_run_minute() {
    const NOW: &str = "2026-12-14 19:42:10";
    let merge_at = |temp: &TempDir, vault: &Path, args: &[&str]| {
        let mut full = vec!["merge"];
        full.extend_from_slice(args);
        configured(temp, vault, &full, None)
            .env("BOB_NOW", NOW)
            .output()
            .expect("run bob task merge")
    };
    let fixture = |name: &str| {
        let temp = TempDir::new(name);
        let vault = merge_vault(&temp);
        write_file(
            &vault.join("inbox.md"),
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n- [ ] #task Bench task ^bench\n\t- Try pgbench at 10k TPS\n- [ ] #task Weekly sync [repeat:: every week] ^weekly\n- [-] #task Closed source [cancelled:: 2026-12-01] ^closed\n",
        );
        write_blocked_tasks_settings(&vault);
        (temp, vault)
    };
    let tail = "- [ ] #task Weekly sync [repeat:: every week] ^weekly\n\n\
                ### Done & Canceled\n\n";

    // Into a task: the LINKS provenance carries no stamp; the line does.
    let (temp, vault) = fixture("bob-task-merge-minute-task");
    let dry = merge_at(
        &temp,
        &vault,
        &["-o", "-d", "-f", "json", "-i", "db:upgrade", "inbox:bench"],
    );
    assert_exit(&dry, 0);
    let real = merge_at(
        &temp,
        &vault,
        &["-o", "-f", "json", "-i", "db:upgrade", "inbox:bench"],
    );
    assert_exit(&real, 0);
    assert_eq!(parse_json(&dry)["merges"], parse_json(&real)["merges"]);
    let inbox = fs::read_to_string(vault.join("inbox.md")).expect("inbox");
    let body = inbox.split_once("## Tasks\n").expect("tasks section").1;
    assert_eq!(
        body.split_once('\n').expect("stats strip").1,
        format!(
            "\n{tail}\
             - [-] #task Bench task [closed_at:: 2026-12-14T19:42] \
             [cancelled:: 2026-12-14] ^bench\n\
             \t- 🪢 **LINKS:** merged into [[db#^upgrade]]\n\
             \t- Try pgbench at 10k TPS\n\
             - [-] #task Closed source [cancelled:: 2026-12-01] ^closed\n"
        )
    );
    assert_eq!(
        task_instant_lints(&vault, NOW),
        Vec::<serde_json::Value>::new()
    );

    // Into a section: the Cancel Log entry and the line share the minute.
    let (temp, vault) = fixture("bob-task-merge-minute-section");
    let output = merge_at(
        &temp,
        &vault,
        &["-o", "-i", "dev", "-s", "Future Work", "inbox:bench"],
    );
    assert_exit(&output, 0);
    let inbox = fs::read_to_string(vault.join("inbox.md")).expect("inbox");
    let body = inbox.split_once("## Tasks\n").expect("tasks section").1;
    assert_eq!(
        body.split_once('\n').expect("stats strip").1,
        format!(
            "\n{tail}\
             - [-] #task Bench task [closed_at:: 2026-12-14T19:42] \
             [cancelled:: 2026-12-14] ^bench\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-12-14 19:42* — 📥 merged into [[dev#Future Work]]\n\
             \t- Try pgbench at 10k TPS\n\
             - [-] #task Closed source [cancelled:: 2026-12-01] ^closed\n"
        )
    );
    assert_eq!(
        task_instant_lints(&vault, NOW),
        Vec::<serde_json::Value>::new()
    );

    // Recurring and closed sources stay refused.
    let (temp, vault) = fixture("bob-task-merge-minute-refusals");
    let before = fs::read_to_string(vault.join("inbox.md")).expect("inbox");
    for (source, code) in [
        ("inbox:weekly", "merge_source_recurring"),
        ("inbox:closed", "merge_source_closed"),
    ] {
        let output = merge_at(
            &temp,
            &vault,
            &["-f", "json", "-i", "db:upgrade", source],
        );
        assert_exit(&output, 1);
        assert_eq!(parse_json(&output)["error"]["code"], code, "{source}");
    }
    assert_eq!(
        fs::read_to_string(vault.join("inbox.md")).expect("inbox"),
        before
    );
}

#[test]
fn merge_links_a_reading_in_a_section_and_leaves_its_task_alone() {
    let temp = TempDir::new("bob-task-merge-reading");
    let vault = merge_vault(&temp);
    let day = vault.join("day.md");
    let inbox = concat!(
        "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
        "- [ ] #task #ref [[ref/papers/harbor|Harbor cranes]] ^ref-harbor\n",
        "\t- Skim part two\n",
        "- [ ] #task Bench task ^bench\n",
    );
    write_file(&vault.join("inbox.md"), inbox);
    write_file(
        &vault.join("ref/papers/harbor.md"),
        "---\ntype: [[ref]]\ntitle: Harbor cranes\n---\n# Harbor cranes\n",
    );
    let day_text =
        "## Pomodoros\n\n- [ ] READ (0900-0930)\n\t- [[inbox#^ref-harbor]]\n";
    write_file(&day, day_text);
    let into = ["-o", "-i", "dev", "-s", "Future Work"];
    let run = |extra: &[&str]| {
        let args = [&into[..], extra].concat();
        let output = run_merge(&temp, &vault, &args, Some(&day));
        assert_exit(&output, 0);
        output
    };
    let text =
        |output: &Output| String::from_utf8_lossy(&output.stdout).into_owned();

    let preview = text(&run(&["-d", "inbox:ref-harbor"]));
    assert!(
        preview.contains("⤵ Would link 1 reading in “Future Work” · dev.md"),
        "{preview}"
    );
    assert!(
        preview.contains("🔗 Harbor cranes   inbox.md:7 · stays "),
        "{preview}"
    );
    assert!(
        preview.contains("ℹ 1 note stays with “Harbor cranes”"),
        "{preview}"
    );
    assert!(!preview.contains("Cancelled"), "{preview}");

    let json = parse_json(&run(&["-f", "json", "inbox:ref-harbor"]));
    let record = &json["merges"][0];
    assert_eq!(record["outcome"], "linked", "{json}");
    assert_eq!(record["previous_status"], record["status_symbol"]);
    assert_eq!(json["applied_paths"], serde_json::json!(["dev.md"]));
    let dev = fs::read_to_string(vault.join("dev.md")).expect("read dev");
    assert!(
        dev.contains(
            "- existing note\n- [[ref/papers/harbor|Harbor cranes]]\n\n## Tasks"
        ),
        "{dev}"
    );
    let read = |name: &str| {
        fs::read_to_string(vault.join(name)).expect("read vault note")
    };
    assert_eq!(read("inbox.md"), inbox);
    assert_eq!(read("day.md"), day_text);
    assert_reconcile_no_changes(&reconcile_dry(&vault, &day));

    let again = text(&run(&["inbox:ref-harbor"]));
    assert!(
        again.contains("⤵ Already linked in “Future Work” · dev.md"),
        "{again}"
    );
    assert_eq!(read("dev.md"), dev);

    let mixed = text(&run(&["-d", "inbox:bench", "inbox:ref-harbor"]));
    assert!(
        mixed.contains("⤵ Would merge 1 task and link 1 reading into “"),
        "{mixed}"
    );
}

const QUESTION_ALBUM: &str = concat!(
    "---\ntype: \"[[album]]\"\nparent: \"[[dev]]\"\nemoji: ❓\n",
    "summary: Open questions.\n",
    "record:\n  noun: question\n  label: Question\n  dated_notes: true\n",
    "  fields:\n    status:\n      required: true\n",
    "      values:\n        open: \"Open\"\n",
    "---\n\n# Questions\n",
);

const DISK_LIFE: &str = concat!(
    "---\nparent: \"[[question]]\"\ntype: \"[[record]]\"\n",
    "title: How long will the disk last?\nstatus: open\n",
    "created: 2026-10-01T09:00\n---\n",
);

const ESSAY: &str = concat!(
    "---\ntype: \"[[prose]]\"\nparent: \"[[dev]]\"\ntitle: On disks\n",
    "summary: Why disks fill.\nsection_numbers: false\n---\n\nOpening.\n\n- One\n  - Two\n\n## Causes\n\nLogs grow.\n",
);

const LAB: &str = concat!(
    "---\nparent: \"[[dev]]\"\ntype: \"[[notebook]]\"\n",
    "summary: Bench notes.\n---\n\n# Lab\n\n",
    "- Old note [created::2026-10-01] ^old\n  - Detail\n\n",
);
const LAB_IDEAS: &str = "## Ideas\n\n- First idea [created::2026-10-02]\n";

/// A vault with a dated album, an undated one, a notebook, a prose note, and
/// a source that holds every kind of checkbox.
struct NoteVault {
    temp: TempDir,
    vault: PathBuf,
}

impl NoteVault {
    fn new(name: &str) -> Self {
        let temp = TempDir::new(name);
        init_vault_sync_pair(&temp);
        let vault = merge_vault(&temp);
        let this = Self { temp, vault };
        write_blocked_tasks_settings(&this.vault);
        this.write("day.md", "## Pomodoros\n");
        this.write("question.md", QUESTION_ALBUM);
        this.write("question/disk_life.md", DISK_LIFE);
        this.write(
            "idea.md",
            &QUESTION_ALBUM
                .replace("question", "idea")
                .replace("  dated_notes: true\n", ""),
        );
        this.write(
            "idea/raid.md",
            &DISK_LIFE
                .replace("[[question]]", "[[idea]]")
                .replace("How long will the disk last?", "RAID"),
        );
        this.write("essay.md", ESSAY);
        this.write("lab.md", &format!("{LAB}{LAB_IDEAS}"));
        this.write(
            "inbox.md",
            concat!(
                "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
                "- [ ] #task Watch the disk ^watch\n",
                "\t- [ ] Ask Ana\n",
                "\t\t- [x] She has a graph\n",
                "\t- [-] Buy a bigger one\n",
                "\t1. [ ] Read the logs\n",
                "\t- Example:\n",
                "\t\t```\n\t\t- [ ] sample\n\t\t```\n",
                "- [ ] #task Clean up ^clean\n",
                "- [ ] #task #ref [[ref/papers/harbor|Harbor cranes]] ^ref-harbor\n",
            ),
        );
        this.write(
            "ref/papers/harbor.md",
            "---\ntype: [[ref]]\ntitle: Harbor cranes\n---\n# Harbor cranes\n",
        );
        write_file(
            &this.temp.path().join("config.yml"),
            "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
        );
        git_in(&this.vault, ["add", "-A"]);
        git_in(&this.vault, ["commit", "-q", "-m", "fixture"]);
        assert_exit(&this.bob(&["albums", "sync"], None), 0);
        assert_exit(&this.bob(&["notebooks", "sync"], None), 0);
        this
    }

    fn write(&self, name: &str, text: &str) {
        write_file(&self.vault.join(name), text);
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.vault.join(name))
            .unwrap_or_else(|error| panic!("read {name}: {error}"))
    }

    /// Run `bob` at a fixed minute, as the named agent when there is one.
    fn bob(&self, args: &[&str], agent: Option<&str>) -> Output {
        let day = self.vault.join("day.md");
        let mut command = configured(&self.temp, &self.vault, &[], Some(&day));
        let mut plain = bob_command();
        for (key, value) in command
            .env("BOB_NOW", "2026-12-24 10:15:00")
            .env("BOB_CONFIG_FILE", self.temp.path().join("config.yml"))
            .env("HOSTNAME", "apollo")
            .get_envs()
        {
            match value {
                Some(value) => plain.env(key, value),
                None => plain.env_remove(key),
            };
        }
        match agent {
            Some(name) => plain.env("BOB_TEST_AGENT_NAME", name),
            None => plain.env_remove("BOB_TEST_AGENT_NAME"),
        };
        plain.args(args).output().expect("run bob")
    }

    fn merge(&self, args: &[&str]) -> Output {
        self.bob(&[&["task", "merge", "-o"], args].concat(), None)
    }

    fn merge_json(&self, args: &[&str]) -> serde_json::Value {
        let output = self.merge(&[&["-f", "json"], args].concat());
        assert_exit(&output, 0);
        parse_json(&output)
    }

    /// Bob's own checks accept the notes and have nothing to rewrite.
    fn assert_clean(&self) {
        let checked = |args: &[&str]| {
            let output = self.bob(args, None);
            assert_exit(&output, 0);
            output
        };
        let records = parse_json(&checked(&["records", "check", "-f", "json"]));
        for album in records["types"].as_array().expect("record types") {
            assert_eq!(album["findings"], serde_json::json!([]), "{album}");
        }
        let notebooks =
            parse_json(&checked(&["notebooks", "check", "-f", "json"]));
        assert_eq!(notebooks["counts"]["notebooks"], 1, "{notebooks}");
        assert_eq!(notebooks["counts"]["errors"], 0, "{notebooks}");
        assert_eq!(notebooks["counts"]["warnings"], 0, "{notebooks}");
        checked(&["prose", "format", "--all", "--check"]);
        let prose = parse_json(&checked(&["prose", "-f", "json"]));
        for note in prose["notes"].as_array().expect("prose notes") {
            assert_eq!(note["findings"], serde_json::json!([]), "{note}");
        }
        // Track pages wait for `bob albums sync`, as they do after a capture.
        let albums = parse_json(&checked(&["albums", "check", "-f", "json"]));
        for album in albums["albums"].as_array().expect("albums") {
            for issue in album["issues"].as_array().expect("album issues") {
                let code = issue["code"].as_str().expect("issue code");
                assert!(
                    code == "album_tracks_stale"
                        || code.ends_with("_description_missing"),
                    "{issue}"
                );
            }
        }
        assert_reconcile_no_changes(&reconcile_dry(
            &self.vault,
            &self.vault.join("day.md"),
        ));
    }
}

/// What `^watch` leaves beneath its title in a note that holds no tasks.
const WATCH_NOTES: &str = concat!(
    "  - Ask Ana\n",
    "    - She has a graph\n",
    "  - ~~Buy a bigger one~~\n",
    "  1. Read the logs\n",
    "  - Example:\n",
    "    ```\n    - [ ] sample\n    ```\n",
);

#[test]
fn merge_into_a_note_without_tasks_passes_every_check() {
    let deeper_notes = WATCH_NOTES
        .lines()
        .map(|line| format!("  {line}\n"))
        .collect::<String>();
    for (into, path, body, link) in [
        (
            &["-i", "question/disk_life"][..],
            "question/disk_life.md",
            format!(
                "\n## Notes\n\n- *2026-12-24 10:15* — Watch the disk\n{WATCH_NOTES}"
            ),
            "question/disk_life#Notes",
        ),
        (
            &["-i", "question/disk_life", "-s", "raw evidence"],
            "question/disk_life.md",
            format!("\n## Raw Evidence\n\n- Watch the disk\n{WATCH_NOTES}"),
            "question/disk_life#Raw Evidence",
        ),
        (
            &["-i", "idea/raid"],
            "idea/raid.md",
            format!("\n## Notes\n\n- Watch the disk\n{WATCH_NOTES}"),
            "idea/raid#Notes",
        ),
        (
            &["-i", "essay", "-s", "causes"],
            "essay.md",
            format!(
                "\n## Causes\n\n- Watch the disk\n{WATCH_NOTES}\nLogs grow.\n"
            ),
            "essay#Causes",
        ),
        (
            &["-i", "essay", "-s", "Loose Ends"],
            "essay.md",
            format!("\n## Loose Ends\n\n- Watch the disk\n{WATCH_NOTES}"),
            "essay#Loose Ends",
        ),
        (
            &["-i", "lab"],
            "lab.md",
            format!(
                "{LAB}- Watch the disk [created::2026-12-24]\n{WATCH_NOTES}\n{LAB_IDEAS}"
            ),
            "lab",
        ),
        (
            &["-i", "lab", "-s", "ideas"],
            "lab.md",
            format!(
                "{LAB}{LAB_IDEAS}\n- Watch the disk [created::2026-12-24]\n{WATCH_NOTES}"
            ),
            "lab#Ideas",
        ),
        (
            &["-i", "lab", "-s", "Next Steps"],
            "lab.md",
            format!(
                "{LAB}{LAB_IDEAS}\n## Next Steps\n\n- Watch the disk [created::2026-12-24]\n{WATCH_NOTES}"
            ),
            "lab#Next Steps",
        ),
        (
            &["-i", "lab:old"],
            "lab.md",
            format!(
                "{}\n  - Watch the disk\n{deeper_notes}\n{LAB_IDEAS}",
                LAB.trim_end()
            ),
            "lab#^old",
        ),
    ] {
        let vault = NoteVault::new("bob-task-merge-notes");
        vault.assert_clean();
        let before = vault.read(path);
        let args = [into, &["inbox:watch"]].concat();
        let dry = vault.merge_json(&[&["-d"], &args[..]].concat());
        assert_eq!(vault.read(path), before, "{into:?}");
        let live = vault.merge_json(&args);
        assert_eq!(dry["merges"], live["merges"], "{into:?}");

        let after = vault.read(path);
        assert!(after.ends_with(&body), "{after}");
        let inbox = vault.read("inbox.md");
        assert!(
            inbox.contains(&format!(
                "\t\t- *2026-12-24 10:15* — 📥 merged into [[{link}]]\n"
            )),
            "{inbox}"
        );
        // The source keeps its own boxes.
        assert!(inbox.contains("\t- [ ] Ask Ana\n"), "{inbox}");
        vault.assert_clean();

        let again = vault.merge_json(&args);
        assert_eq!(again["merges"][0]["outcome"], "unchanged", "{into:?}");
        assert_eq!(again["applied_paths"], serde_json::json!([]));
        assert_eq!(vault.read(path), after);
        assert_eq!(vault.read("inbox.md"), inbox);
    }
}

#[test]
fn merge_into_a_note_writes_the_title_a_capture_would() {
    let targets = [
        ("one", "question/disk_life", None),
        ("two", "question/disk_life", Some("Evidence")),
        ("three", "idea/raid", None),
        ("four", "idea/raid", Some("Next Steps")),
        ("five", "lab", None),
        ("six", "lab", Some("Ideas")),
        ("seven", "lab", Some("Next Steps")),
        ("eight", "lab:old", None),
    ];
    let inbox = "---\ntype: [[area]]\n---\n\n## Tasks\n\n";
    let inbox = targets.iter().fold(inbox.to_string(), |inbox, (id, ..)| {
        format!("{inbox}- [ ] #task Look at {id} ^{id}\n")
    });
    for agent in [None, Some("scout")] {
        let merged = NoteVault::new("bob-task-merge-parity-merge");
        let captured = NoteVault::new("bob-task-merge-parity-capture");
        for (id, note, section) in targets {
            merged.write("inbox.md", &inbox);
            captured.write("inbox.md", &inbox);
            let source = format!("inbox:{id}");
            let mut args = vec!["task", "merge", "-o", "-i", note];
            args.extend(section.iter().flat_map(|title| ["-s", *title]));
            args.push(&source);
            assert_exit(&merged.bob(&args, agent), 0);

            let route = note.replace(':', "+");
            let draft = match section {
                None => format!("@{route} Look at {id}"),
                Some(title) => {
                    let slug = title.to_lowercase().replace(' ', "-");
                    format!("@{route}\n- #{slug}\n  - Look at {id}")
                }
            };
            assert_exit(&captured.bob(&["capture", &draft], agent), 0);
        }
        merged.assert_clean();
        captured.write("inbox.md", &merged.read("inbox.md"));
        let files = |vault: &NoteVault| {
            tree_files(&vault.vault)
                .into_iter()
                .map(|(path, bytes)| {
                    let path = path.strip_prefix(&vault.vault).expect("a note");
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    (path.to_path_buf(), text)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(files(&merged), files(&captured), "{agent:?}");
        let signed = merged.read("question/disk_life.md");
        assert_eq!(signed.contains("scout* — Look at one\n"), agent.is_some());
        assert!(signed.contains("\n- Look at two\n"), "{signed}");
        let lab = merged.read("lab.md");
        assert!(
            lab.contains("\n- Look at five [created::2026-12-24]\n"),
            "{lab}"
        );
        assert!(lab.contains("\n  - Look at eight\n"), "{lab}");
    }
}

#[test]
fn merge_into_a_note_reports_the_note_and_its_section() {
    let vault = NoteVault::new("bob-task-merge-note-report");
    let text =
        |output: Output| String::from_utf8_lossy(&output.stdout).into_owned();
    let record = ["-i", "question/disk_life"];
    let preview =
        text(vault.merge(&[&["-d"], &record[..], &["inbox:watch"]].concat()));
    assert!(
        preview.starts_with(
            "⤵ Would merge 1 task into ❓ How long will the disk last? › Notes  question/disk_life.md\n"
        ),
        "{preview}"
    );
    assert!(
        preview.contains("ℹ 4 checkboxes become plain bullets"),
        "{preview}"
    );
    let link = text(
        vault.merge(&[&["-d"], &record[..], &["inbox:ref-harbor"]].concat()),
    );
    assert!(
        link.starts_with(
            "⤵ Would link 1 reading in ❓ How long will the disk last? › Notes  question/disk_life.md\n"
        ),
        "{link}"
    );

    let json = vault.merge_json(&[&record[..], &["inbox:ref-harbor"]].concat());
    let target = &json["merges"][0]["target"];
    assert_eq!(target["path"], "question/disk_life.md");
    assert_eq!(target["kind"], "section");
    assert_eq!(target["note_kind"], "record");
    assert_eq!(target["title"], "❓ How long will the disk last?");
    assert_eq!(target["section"], "Notes");
    assert_eq!(json["merges"][0]["outcome"], "linked");
    let inbox = vault.read("inbox.md");
    assert!(inbox.contains("- [ ] #task #ref "), "{inbox}");
    vault.assert_clean();

    let prose =
        vault.merge_json(&["-d", "-i", "essay", "-s", "causes", "inbox:clean"]);
    let target = &prose["merges"][0]["target"];
    assert_eq!(target["note_kind"], "prose");
    assert_eq!(target["title"], "On disks");
    assert_eq!(target["section"], "Causes");
    for (into, headline, place) in [
        (&["-i", "lab"][..], "📓 Lab  lab.md", ["notebook", "", ""]),
        (
            &["-i", "lab", "-s", "ideas"],
            "📓 Lab › Ideas  lab.md",
            ["section", "Ideas", ""],
        ),
        (
            &["-i", "[[lab#^old]]"],
            "📓 Lab › ^old  lab.md",
            ["note_bullet", "", "old"],
        ),
    ] {
        let args = [&["-d"], into, &["inbox:watch"]].concat();
        let preview = text(vault.merge(&args));
        assert!(
            preview.starts_with(&format!(
                "⤵ Would merge 1 task into {headline}\n"
            )),
            "{preview}"
        );
        let json = vault.merge_json(&args);
        let target = &json["merges"][0]["target"];
        assert_eq!(target["note_kind"], "notebook");
        assert_eq!(target["title"], "📓 Lab");
        let field = |name: &str| target[name].as_str().unwrap_or_default();
        assert_eq!(["kind", "section", "block_id"].map(field), place);
    }
    let area = vault.merge_json(&[
        "-d",
        "-i",
        "dev",
        "-s",
        "Future Work",
        "inbox:watch",
    ]);
    let target = &area["merges"][0]["target"];
    assert!(target.get("note_kind").is_none(), "{target}");
    assert!(target.get("title").is_none(), "{target}");
}

#[test]
fn merge_refuses_a_note_that_takes_no_tasks_before_writing() {
    let vault = NoteVault::new("bob-task-merge-note-refusals");
    let paths = [
        "inbox.md",
        "lab.md",
        "question.md",
        "question/disk_life.md",
        "essay.md",
    ];
    let before = paths.map(|path| vault.read(path));
    for (into, code, message) in [
        (
            &["-i", "essay"][..],
            "prose_holds_no_tasks",
            "a prose note holds no tasks; name a section: @essay#…",
        ),
        (
            &["-i", "question"],
            "album_holds_no_tasks",
            "question is an album; pick a record: @question/…",
        ),
        (
            &["-i", "question/disk_lif"],
            "record_not_found",
            "record `disk_lif` does not exist in question; did you mean `@question/disk_life`?",
        ),
        (
            &["-i", "question/^new"],
            "merge_creates_no_record",
            "> adds to an existing record; create it first, then merge",
        ),
        (
            &["-i", "ref/papers/harbor", "-s", "Notes"],
            "merge_note_unsupported",
            "ref/papers/harbor is a reference note, so a merge cannot add to it; name a task, a record, a notebook, or a section of an area, project, or prose note",
        ),
        (
            &["-i", "lab", "-s", "idea"],
            "notebook_section_near_miss",
            "no section `idea` in lab.md — did you mean `#ideas`? Write `#\"Idea\"` to create it",
        ),
        (
            &["-i", "lab:odl"],
            "notebook_parent_not_found",
            "no note ^odl in lab.md — did you mean ^old?",
        ),
    ] {
        let args = [&["-f", "json"], into, &["inbox:watch"]].concat();
        let output = vault.merge(&args);
        assert_exit(&output, 1);
        let error = &parse_json(&output)["error"];
        assert_eq!(error["code"], code, "{error}");
        assert_eq!(error["message"], message);
    }
    assert_eq!(paths.map(|path| vault.read(path)), before);
}

#[test]
fn merge_moves_a_question_task_with_its_answer_into_a_record() {
    let vault = NoteVault::new("bob-task-merge-question-source");
    vault.write(
        "inbox.md",
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [ ] #task Why is it full? [type:: QUESTION] ^why\n",
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30* — Logs\n",
            "\t- Asked by Ana\n",
        ),
    );
    vault.merge_json(&["-i", "question/disk_life", "inbox:why"]);
    let record = vault.read("question/disk_life.md");
    assert!(
        record.contains("- *2026-12-24 10:15* — Why is it full?\n"),
        "{record}"
    );
    assert!(
        record.contains("  - *2026-12-22 19:30* — Logs\n"),
        "{record}"
    );
    assert!(record.contains("  - Asked by Ana\n"), "{record}");
    vault.assert_clean();
}

#[test]
fn a_filed_task_leaves_today_and_reconcile_changes_nothing() {
    let day = concat!(
        "## Pomodoros\n\n- [ ] (0900-0930) — BUILD\n",
        "\t- [[inbox#^watch]]\n\t- [[inbox#^clean]]\n",
    );
    for (into, capture) in [
        (&["-i", "dev", "-s", "future-work"][..], "@dev#future-work"),
        (&["-i", "dev", "-s", "Someday"], "@dev#someday"),
        (&["-i", "lab"], "@lab"),
        (&["-i", "lab", "-s", "ideas"], "@lab#ideas"),
        (&["-i", "question/disk_life"], "@question/disk_life"),
        (&["-i", "essay", "-s", "causes"], "@essay#causes"),
    ] {
        for from_capture in [false, true] {
            let vault = NoteVault::new("bob-task-merge-today");
            vault.write("day.md", day);
            // Bob settles the fixture first, so the merge owns any change.
            let reconcile = || {
                let args = ["task", "reconcile", "-r", "0"];
                assert_exit(&vault.bob(&args, None), 0);
                tree_files(&vault.vault)
            };
            reconcile();
            if from_capture {
                let draft = format!("@inbox+watch > {capture}");
                assert_exit(&vault.bob(&["capture", &draft], None), 0);
            } else {
                let args = [into, &["inbox:watch"]].concat();
                let dry = vault.merge_json(&[&["-d"], &args[..]].concat());
                let live = vault.merge_json(&args);
                assert_eq!(dry["merges"], live["merges"], "{into:?}");
                let merge = &live["merges"][0];
                assert_eq!(merge["links_pruned"], 1, "{merge}");
                assert!(
                    merge["consequences"]
                        .as_array()
                        .expect("consequences")
                        .iter()
                        .any(|row| row["text"]
                            == "“Watch the disk” leaves BUILD"),
                    "{merge}"
                );
                let applied = live["applied_paths"].to_string();
                assert!(applied.contains("\"day.md\""), "{applied}");
            }
            assert_eq!(
                vault.read("day.md"),
                day.replace("\t- [[inbox#^watch]]\n", ""),
                "{into:?} from_capture={from_capture}"
            );
            let inbox = vault.read("inbox.md");
            assert_eq!(inbox.matches("📥 merged into").count(), 1, "{inbox}");
            let filed = tree_files(&vault.vault);
            assert!(
                filed == reconcile(),
                "reconcile changed the vault: {into:?} from_capture={from_capture}"
            );
        }
    }
}

#[test]
fn a_quoted_section_keeps_its_spelling_in_every_note_type() {
    for (into, path, title_case) in [
        ("dev", "dev.md", "Tools For Ios"),
        ("lab", "lab.md", "Tools For iOS"),
        ("essay", "essay.md", "Tools For iOS"),
        (
            "question/disk_life",
            "question/disk_life.md",
            "Tools For iOS",
        ),
    ] {
        let vault = NoteVault::new("bob-task-merge-quoted");
        let args = ["-i", into, "-s", "\"ideas for iOS\"", "inbox:clean"];
        let json = vault.merge_json(&args);
        let target = &json["merges"][0]["target"];
        assert_eq!(target["section"], "ideas for iOS", "{into}");
        assert_eq!(target["created"], true, "{into}");
        let note = vault.read(path);
        assert!(note.contains("\n## ideas for iOS\n\n- "), "{note}");
        let again = vault.merge_json(&args);
        assert_eq!(again["merges"][0]["outcome"], "unchanged", "{into}");

        let args = ["-i", into, "-s", "tools for iOS", "inbox:watch"];
        vault.merge_json(&args);
        let note = vault.read(path);
        assert!(note.contains(&format!("\n## {title_case}\n\n- ")), "{note}");
    }

    // Quotes also ask for a heading that a near miss would refuse.
    let vault = NoteVault::new("bob-task-merge-quoted-near-miss");
    let refused = vault.merge(&[
        "-f",
        "json",
        "-i",
        "dev",
        "-s",
        "Future",
        "inbox:clean",
    ]);
    assert_exit(&refused, 1);
    let code = &parse_json(&refused)["error"]["code"];
    assert_eq!(code, "merge_section_near_duplicate");
    vault.merge_json(&["-i", "dev", "-s", "\"Future\"", "inbox:clean"]);
    let dev = vault.read("dev.md");
    assert!(dev.ends_with("\n## Future\n\n- Clean up\n"), "{dev}");
}

#[test]
fn a_merge_into_a_section_lands_where_a_capture_does() {
    let vault = NoteVault::new("bob-task-merge-placement");
    let area = "---\ntype: [[area]]\n---\n\n";
    let source = format!("{area}## Tasks\n\n- [ ] #task Clean up ^clean\n");
    for (before, after) in [
        (
            "## Ideas\n\n- one\n\t- child\n",
            "\n### Later\n\n- two\n\n## Next\n",
        ),
        ("## Ideas\n\n- one\n", "\nProse.\n\n#### Deep\n\n- two\n"),
        ("## Ideas\n\n", "\n### Later\n\n- two\n"),
        ("## Ideas\n\n", "\nProse.\n\n### Later\n"),
        (
            "## Ideas\n\n- one\n",
            "\n```\n### Not a heading\n```\n\n### Later\n\n- two\n",
        ),
    ] {
        // The blank line below an empty section's heading is the writer's.
        let empty = before == "## Ideas\n\n";
        let body = if empty { "## Ideas\n" } else { before };
        let note = format!("{area}{body}{after}");
        vault.write("dev.md", &note);
        vault.write("inbox.md", &source);
        vault.merge_json(&["-i", "dev", "-s", "ideas", "inbox:clean"]);
        let merged = vault.read("dev.md");
        assert_eq!(merged, format!("{area}{before}- Clean up\n{after}"));

        vault.write("dev.md", &note);
        let capture = vault.bob(&["capture", "@dev#ideas Clean up"], None);
        assert_exit(&capture, 0);
        let captured = vault.read("dev.md");
        assert_eq!(merged, captured.replace(" [created::2026-12-24]", ""));
    }
}

#[test]
fn a_filed_bullet_stays_apart_from_the_text_beside_it() {
    let vault = NoteVault::new("bob-task-merge-text-beside");
    let inbox = vault.read("inbox.md");
    let (prose, _) = ESSAY.split_once("Opening.").expect("frontmatter");
    let area = "---\ntype: [[area]]\n---\n\n";
    for (into, front, ending) in [
        ("dev", area, "\n"),
        ("dev", area, "\r\n"),
        ("essay", prose, "\n"),
        ("essay", prose, "\r\n"),
    ] {
        let path = format!("{into}.md");
        for (section, filed) in [
            (
                "## Ideas\nProse.\n\n## Next\n",
                "## Ideas\n\n- Clean up\n\nProse.\n\n## Next\n",
            ),
            (
                "## Ideas\n\n- One\nLazy.\n\nProse.\n",
                "## Ideas\n\n- One\nLazy.\n- Clean up\n\nProse.\n",
            ),
        ] {
            let bytes =
                |text: &str| format!("{front}{text}").replace('\n', ending);
            vault.write(&path, &bytes(section));
            vault.write("inbox.md", &inbox);
            let args = ["-i", into, "-s", "ideas", "inbox:clean"];
            let json = vault.merge_json(&args);
            let merged = vault.read(&path);
            assert_eq!(merged, bytes(filed), "{into}");

            let merge = &json["merges"][0];
            let line = |place: &str| {
                let path = merge[place]["path"].as_str().expect("a path");
                let line = merge[place]["line"].as_u64().expect("a line");
                let text = vault.read(path);
                let line = text.lines().nth(line as usize - 1);
                line.expect("a line of the note").to_string()
            };
            assert_eq!(line("landing"), "- Clean up", "{merge}");
            assert_eq!(line("target"), "## Ideas", "{merge}");
            assert!(line("retired").starts_with("- [-] #task Clean up "));

            let again = vault.merge_json(&args);
            assert_eq!(again["merges"][0]["outcome"], "unchanged");
            assert_eq!(vault.read(&path), merged, "{into}");

            vault.write(&path, &bytes(section));
            let draft = format!("@{into}#ideas Clean up");
            assert_exit(&vault.bob(&["capture", &draft], None), 0);
            let captured = vault.read(&path);
            assert_eq!(merged, captured.replace(" [created::2026-12-24]", ""));
        }
    }
}

#[test]
fn a_repeated_merge_names_the_heading_it_wrote_to() {
    let vault = NoteVault::new("bob-task-merge-repeat");
    vault.write(
        "db.md",
        concat!(
            "---\ntype: [[area]]\n---\n\n## Tasks\n\n",
            "- [ ] #task Upgrade Postgres ^upgrade\n",
            "\t- **Future Work**\n\t\t- Try logical replication\n",
        ),
    );
    for (args, field, heading) in [
        (
            ["-i", "dev", "-s", "future-work", "inbox:watch"],
            "section",
            "Future Work",
        ),
        (
            ["-i", "dev", "-s", "future-work", "inbox:ref-harbor"],
            "section",
            "Future Work",
        ),
        (
            ["-i", "db:upgrade", "-D", "future work", "inbox:clean"],
            "drawer",
            "Future Work",
        ),
    ] {
        let first = vault.merge_json(&args);
        let again = vault.merge_json(&args);
        assert_ne!(first["merges"][0]["outcome"], "unchanged", "{args:?}");
        assert_eq!(again["merges"][0]["outcome"], "unchanged", "{args:?}");
        for run in [&first, &again] {
            let target = &run["merges"][0]["target"];
            assert_eq!(target[field], heading, "{args:?}");
            assert_eq!(target["created"], false, "{args:?}");
        }
        let text = vault.merge(&args);
        let text = String::from_utf8_lossy(&text.stdout);
        let headline = text.lines().next().expect("a headline");
        assert!(headline.contains(&format!(" › {heading}")), "{headline}");
    }
}

#[test]
fn a_merge_writes_the_configured_label() {
    let vault = NoteVault::new("bob-task-merge-label");
    write_file(
        &vault.temp.path().join("config.yml"),
        "relations:\n  merge_labels:\n    - folded into\n    - merged into\n",
    );
    let args = ["-i", "db:upgrade", "inbox:clean"];
    let dry = vault.merge_json(&[&["-d"], &args[..]].concat());
    let live = vault.merge_json(&args);
    assert_eq!(dry["merges"], live["merges"]);
    assert_eq!(live["merges"][0]["label"], "folded into");
    let inbox = vault.read("inbox.md");
    assert!(
        inbox.contains("🪢 **LINKS:** folded into [[db#^upgrade]]"),
        "{inbox}"
    );
    let db = vault.read("db.md");
    assert!(db.contains("[[inbox#^clean]] (folded into)"), "{db}");
    let again = vault.merge_json(&args);
    assert_eq!(again["merges"][0]["outcome"], "unchanged");
    assert_eq!(again["applied_paths"], serde_json::json!([]));
}

#[test]
fn a_task_merged_under_a_configured_label_is_never_restored() {
    let vault = NoteVault::new("bob-task-merge-label-restore");
    vault.merge_json(&["-i", "db:upgrade", "inbox:clean"]);
    let config = vault.temp.path().join("config.yml");
    let folded = "relations:\n  merge_labels: [folded into]\n";
    write_file(&config, folded);
    vault.merge_json(&["-i", "db:upgrade", "inbox:watch"]);

    // Archive both tasks as they are.
    let inbox = vault.read("inbox.md");
    let (_, tasks) = inbox.split_once("## Tasks\n").expect("tasks");
    vault.write(
        "inbox.md",
        "---\ntype: [[area]]\ndone_tasks: \"[[done/inbox_done]]\"\n---\n\n## Tasks\n",
    );
    vault.write(
        "done/inbox_done.md",
        &format!(
            "---\nparent: \"[[inbox]]\"\ntype: \"[[done]]\"\n---\n\n{tasks}"
        ),
    );
    let before = vault_files(&vault);
    let restore = |id: &str| {
        let args = ["-f", "json", "-o", "-r", "done/inbox_done", "-b", id];
        vault.bob(&[&["task", "restore"], &args[..]].concat(), None)
    };
    for (config_text, ids) in [
        (folded, &["watch", "clean"][..]),
        // An unreadable config leaves the default label.
        ("relations: [\n", &["clean"]),
    ] {
        write_file(&config, config_text);
        for id in ids {
            let refused = restore(id);
            assert_exit(&refused, 1);
            let error = &parse_json(&refused)["error"];
            assert_eq!(error["code"], "restore_merge_tombstone", "{error}");
        }
    }
    assert!(before == vault_files(&vault), "a refused restore wrote");
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The stable key of a task in `inbox.md` that has no ID.
fn inbox_key(text: &str) -> String {
    format!("inbox.md@{}", &sha256(text.as_bytes())[..8])
}

/// The vault's files by relative path.
fn vault_files(vault: &NoteVault) -> BTreeMap<PathBuf, Vec<u8>> {
    tree_files(&vault.vault)
        .into_iter()
        .map(|(path, bytes)| {
            let path = path.strip_prefix(&vault.vault).expect("a vault path");
            (path.to_path_buf(), bytes)
        })
        .collect()
}

/// Every kind of destination that takes a source with no ID.
const NOTE_PLACES: &[&[&str]] = &[
    &["-i", "dev", "-s", "future-work"],
    &["-i", "dev", "-s", "Someday"],
    &["-i", "inbox", "-s", "Ideas"],
    &["-i", "question/disk_life"],
    &["-i", "question/disk_life", "-s", "Evidence"],
    &["-i", "idea/raid"],
    &["-i", "essay", "-s", "causes"],
    &["-i", "lab"],
    &["-i", "lab", "-s", "ideas"],
    &["-i", "lab:old"],
];

#[test]
fn a_task_with_no_id_files_like_one_with_an_id() {
    let with = NoteVault::new("bob-task-merge-with-ids");
    let without = NoteVault::new("bob-task-merge-without-ids");
    let inbox = with.read("inbox.md");
    let ids = ["watch", "clean", "ref-harbor"];
    let strip = |text: &str| {
        ids.iter().fold(text.to_string(), |text, id| {
            text.replace(&format!(" ^{id}"), "")
        })
    };
    let locators = ids.map(|id| format!("inbox:{id}"));
    let keys = [
        inbox_key("Watch the disk"),
        inbox_key("Clean up"),
        inbox_key("[[ref/papers/harbor|Harbor cranes]]"),
    ];
    let temporary = |text: &str| text.contains("bob-merge-source");
    for into in NOTE_PLACES {
        with.write("inbox.md", &inbox);
        without.write("inbox.md", &strip(&inbox));
        let args = |sources: &[String; 3]| {
            into.iter()
                .map(|arg| arg.to_string())
                .chain(sources.iter().cloned())
                .collect::<Vec<_>>()
        };
        let (named, keyed) = (args(&locators), args(&keys));
        let named = named.iter().map(String::as_str).collect::<Vec<_>>();
        let keyed = keyed.iter().map(String::as_str).collect::<Vec<_>>();

        let before = vault_files(&without);
        let dry = without.merge_json(&[&["-d"], &keyed[..]].concat());
        let human = without.merge(&[&["-d"], &keyed[..]].concat());
        assert!(!temporary(&format_output(&human)), "{into:?}");
        assert!(before == vault_files(&without), "a dry run wrote: {into:?}");
        let expected = with.merge_json(&named);
        let mut live = without.merge_json(&keyed);
        assert!(!temporary(&live.to_string()), "{live}");
        for field in ["merges", "planned_paths", "write_images"] {
            assert_eq!(dry[field], live[field], "{into:?} {field}");
        }
        assert_eq!(live["planned_paths"], expected["planned_paths"]);
        assert_eq!(live["summary"], expected["summary"]);

        // The reports differ only in how they name the sources.
        for (index, key) in keys.iter().enumerate() {
            let source = live["merges"][index]["source"]
                .as_object_mut()
                .expect("a source");
            assert!(!source.contains_key("block_id"), "{source:?}");
            let shown = source.remove("key");
            assert_eq!(shown, Some(serde_json::json!(key)));
            source.insert("block_id".into(), ids[index].into());
        }
        assert_eq!(live["merges"], expected["merges"], "{into:?}");

        // So do the notes.
        let stripped = vault_files(&with)
            .into_iter()
            .map(|(path, bytes)| {
                let text = String::from_utf8(bytes).expect("UTF-8");
                (path, strip(&text))
            })
            .collect::<BTreeMap<_, _>>();
        let filed = vault_files(&without);
        for (path, bytes) in &filed {
            let text = std::str::from_utf8(bytes).expect("UTF-8");
            assert!(!temporary(text), "{into:?} {}", path.display());
            assert_eq!(text, stripped[path], "{into:?} {}", path.display());
        }
        assert_eq!(filed.len(), stripped.len(), "{into:?}");

        let again = without.merge_json(&keyed);
        for merge in again["merges"].as_array().expect("merges") {
            assert_eq!(merge["outcome"], "unchanged", "{into:?} {merge}");
            assert!(merge.get("landing").is_none(), "{merge}");
            assert!(merge.get("retired").is_none(), "{merge}");
        }
        assert_eq!(again["planned_paths"], serde_json::json!([]));
        assert_eq!(again["write_images"], serde_json::json!([]));
        assert!(filed == vault_files(&without), "a repeat wrote: {into:?}");
    }
    without.assert_clean();
    let log = git_in(&without.vault, ["log", "-p", "--all"]);
    assert!(!temporary(&String::from_utf8_lossy(&log.stdout)));
}

#[test]
fn a_repeated_key_never_files_an_equal_task() {
    let vault = NoteVault::new("bob-task-merge-twins");
    let twin = "- [ ] #task Clean up\n";
    vault.write(
        "inbox.md",
        &format!("---\ntype: [[area]]\n---\n\n## Tasks\n\n{twin}{twin}"),
    );
    let key = inbox_key("Clean up");
    let args = ["-f", "json", "-i", "dev", "-s", "future-work", &key];
    let first = vault.merge(&args);
    assert_exit(&first, 0);
    assert_eq!(parse_json(&first)["merges"][0]["outcome"], "merged");
    let filed = vault_files(&vault);
    for _ in 0..2 {
        // Bob settles the cancelled twin below the open one, which then has
        // this key.
        let again = vault.merge(&args);
        assert_exit(&again, 1);
        let error = &parse_json(&again)["error"];
        assert_eq!(error["code"], "merge_source_twin_filed", "{error}");
        assert!(filed == vault_files(&vault), "a repeat wrote");
    }
    let dev = vault.read("dev.md");
    assert_eq!(dev.matches("- Clean up").count(), 1, "{dev}");
}

#[test]
fn a_merge_reports_what_it_writes_and_where() {
    let vault = NoteVault::new("bob-task-merge-report");
    let day = concat!(
        "## Pomodoros\n\n- [ ] (0900-0930) — BUILD\n",
        "\t- [[inbox#^clean]]\n",
    );
    // The section is below the tasks, so settling them moves it.
    let inbox = format!("{}\n## Ideas\n\n- one\n", vault.read("inbox.md"));
    let tasks: &[&[&str]] = &[
        &["-i", "db:upgrade"],
        &["-i", "db:upgrade", "-D", "Fresh"],
        &["-i", "inbox:watch"],
    ];
    for into in NOTE_PLACES.iter().chain(tasks) {
        vault.write("inbox.md", &inbox);
        vault.write("day.md", day);
        let args = [into, &["inbox:clean"][..]].concat();
        let dry = vault.merge_json(&[&["-d"], &args[..]].concat());
        let before = vault_files(&vault);
        let live = vault.merge_json(&args);
        let after = vault_files(&vault);
        for field in ["merges", "planned_paths", "write_images"] {
            assert_eq!(dry[field], live[field], "{into:?} {field}");
        }

        // Exactly the files that changed, with their hashes.
        let changed = after
            .iter()
            .filter(|(path, bytes)| before.get(*path) != Some(bytes))
            .map(|(path, _)| path.to_str().expect("a path"))
            .collect::<BTreeSet<_>>();
        let listed = |field: &str| {
            live[field]
                .as_array()
                .expect(field)
                .iter()
                .map(|path| path.as_str().expect("a path"))
                .collect::<Vec<_>>()
        };
        let planned = listed("planned_paths");
        assert_eq!(planned.iter().copied().collect::<BTreeSet<_>>(), changed);
        assert_eq!(planned.len(), changed.len(), "{planned:?}");
        assert_eq!(planned, listed("applied_paths"), "{into:?}");
        assert!(planned.contains(&"day.md"), "{planned:?}");
        let images = planned
            .iter()
            .map(|path| {
                serde_json::json!({
                    "path": path,
                    "before_sha256": sha256(&before[Path::new(path)]),
                    "after_sha256": sha256(&after[Path::new(path)]),
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(live["write_images"], serde_json::json!(images));

        // Every line is the line in the file as it is now.
        let merge = &live["merges"][0];
        let line = |place: &serde_json::Value| {
            let path = place["path"].as_str().expect("a path");
            let line = place["line"].as_u64().expect("a line") as usize;
            let text = std::str::from_utf8(&after[Path::new(path)]);
            let text = text.expect("UTF-8").lines().nth(line - 1);
            text.expect("a line of the note").to_string()
        };
        let landing = &merge["landing"];
        assert_eq!(landing["path"], merge["target"]["path"]);
        assert_eq!(landing["text"], line(landing), "{into:?}");
        assert!(line(landing).contains("Clean up"), "{landing}");
        assert!(!line(landing).contains("[-]"), "{landing}");
        assert_eq!(merge["retired"]["path"], "inbox.md");
        let retired = line(&merge["retired"]);
        assert!(retired.starts_with("- [-] #task Clean up "), "{retired}");
        let target = &merge["target"];
        if target.get("line").is_some() {
            let named = match target["section"].as_str() {
                Some(section) => format!("## {section}"),
                None => format!(
                    "^{}",
                    target["block_id"].as_str().expect("a block ID")
                ),
            };
            assert!(line(target).ends_with(&named), "{into:?} {target}");
        } else {
            assert_eq!(target["kind"], "notebook", "{target}");
        }
    }
}

#[test]
fn a_summary_says_what_a_merge_did_in_one_sentence() {
    let vault = NoteVault::new("bob-task-merge-summary");
    let inbox = vault.read("inbox.md");
    let disk = "❓ How long will the disk last?";
    for (into, place) in [
        (&["-i", "db:upgrade"][..], "“Upgrade Postgres”".to_string()),
        (
            &["-i", "db:upgrade", "-D", "FUTURE WORK"],
            "“Upgrade Postgres” › FUTURE WORK".to_string(),
        ),
        (
            &["-i", "dev", "-s", "future-work"],
            "dev › Future Work".to_string(),
        ),
        (&["-i", "question/disk_life"], format!("{disk} › Notes")),
        (&["-i", "lab"], "📓 Lab".to_string()),
        (&["-i", "lab:old"], "📓 Lab › ^old".to_string()),
    ] {
        vault.write("inbox.md", &inbox);
        let clean = [into, &["inbox:clean"]].concat();
        let both = [into, &["inbox:clean", "inbox:watch"]].concat();
        let summary = |args: &[&str]| vault.merge_json(args)["summary"].clone();
        let dry = |args: &[&str]| summary(&[&["-d"], args].concat());
        assert_eq!(dry(&both), format!("Merge 2 tasks into {place}"));
        assert_eq!(dry(&clean), format!("Merge 1 task into {place}"));
        assert_eq!(summary(&clean), format!("Merged 1 task into {place}"));
        assert_eq!(summary(&clean), format!("Already merged into {place}"));
        // The task that is already there is not news.
        assert_eq!(summary(&both), format!("Merged 1 task into {place}"));
    }
    let reading = ["-i", "dev", "-s", "future-work", "inbox:ref-harbor"];
    assert_eq!(
        vault.merge_json(&reading)["summary"],
        "Linked 1 reading in dev › Future Work"
    );
    assert_eq!(
        vault.merge_json(&reading)["summary"],
        "Already linked in dev › Future Work"
    );
}

#[test]
fn a_refused_or_failed_merge_has_no_summary() {
    let vault = NoteVault::new("bob-task-merge-no-summary");
    vault.write("inbox.md", &vault.read("inbox.md").replace(" ^clean", ""));
    let before = vault_files(&vault);
    let clean = inbox_key("Clean up");
    let stale = inbox_key("Clean up now");
    for (args, code) in [
        (["-i", "db:upgrade", &clean], "merge_source_needs_id"),
        (["-i", "lab", &stale], "task_not_found"),
        (["-i", "dev", &clean], "merge_into_note_without_section"),
    ] {
        for dry in [&[][..], &["-d"]] {
            let args = [&["-f", "json"], dry, &args[..]].concat();
            let refused = vault.merge(&args);
            assert_exit(&refused, 1);
            let json = parse_json(&refused);
            assert_eq!(json["error"]["code"], code, "{json}");
            assert!(json.get("summary").is_none(), "{json}");
            assert_eq!(json["planned_paths"], serde_json::json!([]));
        }
    }
    assert!(before == vault_files(&vault), "a refusal wrote");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |mode| {
            fs::set_permissions(&vault.vault, fs::Permissions::from_mode(mode))
                .expect("set the vault's mode");
        };
        mode(0o555);
        let failed =
            vault.merge(&["-f", "json", "-r", "0", "-i", "lab", &clean]);
        mode(0o755);
        assert_exit(&failed, 1);
        let json = parse_json(&failed);
        assert_eq!(json["error"]["stage"], "apply", "{json}");
        assert!(json.get("summary").is_none(), "{json}");
        assert_eq!(json["applied_paths"], serde_json::json!([]));
        assert_eq!(
            json["planned_paths"],
            serde_json::json!(["lab.md", "inbox.md"])
        );
    }
}
