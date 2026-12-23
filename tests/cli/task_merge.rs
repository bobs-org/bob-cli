//! CLI coverage for `bob task merge` and `bob task move -t`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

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
