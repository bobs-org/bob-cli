//! `bob projects cancel` and `bob projects reopen` gestures: one guarded
//! transaction per command, authoritative `--dry-run` previews, refusals,
//! no-ops, and the cancel/reopen round trip.

use crate::support::*;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

const NOW: &str = "2026-12-06 12:00:00";

fn gesture_cmd(
    vault: &Path,
    temp: &TempDir,
    action: &str,
    args: &[&str],
) -> std::process::Command {
    let mut cmd = bob_command();
    cmd.arg("projects").arg(action);
    for arg in args {
        cmd.arg(arg);
    }
    cmd.arg("-b").arg(vault);
    cmd.env("BOB_DIR", vault)
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(temp))
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1");
    cmd
}

fn run_gesture(
    vault: &Path,
    temp: &TempDir,
    action: &str,
    args: &[&str],
) -> std::process::Output {
    gesture_cmd(vault, temp, action, args)
        .output()
        .expect("run bob projects gesture")
}

fn online_vault(temp: &TempDir) -> std::path::PathBuf {
    let (vault, _remote, _peer) = init_vault_sync_pair(temp);
    vault
}

fn commit_all(vault: &Path, message: &str) {
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", message]);
    git_in(vault, ["push", "-q"]);
}

fn json_output(output: &std::process::Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!(
            "one JSON envelope expected ({error}):\n{}",
            format_output(output)
        )
    })
}

fn tree_vault(temp: &TempDir) -> std::path::PathBuf {
    let vault = online_vault(temp);
    write_file(
        &vault.join("Alpha.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Ship alpha ^prj\n\n- [ ] #task Write draft ^d1\n- [*] #task Review draft ^d2\n- [/] #task Polish draft ^d3\n- [x] #task Old task ^d4\n",
    );
    write_file(
        &vault.join("Kid.md"),
        "---\ntype: [[project]]\nstatus: wip\nparent: \"[[Alpha]]\"\n---\n\n- [ ] #task Kid work ^prj\n\n- [ ] #task Kid task ^k1\n",
    );
    commit_all(&vault, "tree fixture");
    vault
}

fn head_commit(vault: &Path) -> String {
    stdout(&git_in(vault, ["rev-parse", "HEAD"]))
        .trim()
        .to_string()
}

fn cancel_payload(
    vault: &Path,
    temp: &TempDir,
    args: &[&str],
) -> (std::process::Output, Value) {
    let output = run_gesture(vault, temp, "cancel", args);
    let payload = json_output(&output);
    (output, payload)
}

#[test]
fn cancel_dry_run_matches_real_run_plan() {
    let temp = TempDir::new("bob-cli-projects-cancel-parity");
    let vault = tree_vault(&temp);

    let dry = run_gesture(
        &vault,
        &temp,
        "cancel",
        &["Alpha", "-o", "-d", "-f", "json"],
    );
    assert_success(&dry);
    let dry_payload = json_output(&dry);
    assert_eq!(dry_payload["ok"], true);
    assert_eq!(dry_payload["dry_run"], true);
    assert_eq!(dry_payload["commit"], Value::Null);
    // The dry run writes nothing.
    assert_eq!(
        head_commit(&vault),
        stdout(&git_in(&vault, ["rev-parse", "HEAD"])).trim(),
        "dry run must not commit"
    );

    let real =
        run_gesture(&vault, &temp, "cancel", &["Alpha", "-o", "-f", "json"]);
    assert_success(&real);
    let real_payload = json_output(&real);
    assert_eq!(real_payload["ok"], true);
    assert_eq!(real_payload["dry_run"], false);
    assert_eq!(
        real_payload["commit"]["subject"],
        json!("projects: cancel Alpha with 5 tasks"),
    );
    assert!(real_payload["commit"]["sha"].is_string());

    // Same stamp, same cascade, same write images: the dry run is the
    // authoritative preview of the real run.
    assert_eq!(dry_payload["stamp"], real_payload["stamp"]);
    assert_eq!(dry_payload["cascade"], real_payload["cascade"]);
    assert_eq!(dry_payload["write_images"], real_payload["write_images"]);
    assert_eq!(dry_payload["cascade"]["tasks"], json!(5));
    assert_eq!(dry_payload["cascade"]["in_progress"], json!(1));
    assert_eq!(dry_payload["cascade"]["next"], json!(1));
    assert_eq!(dry_payload["cascade"]["subprojects"], json!(["Kid.md"]));
    assert_eq!(dry_payload["cascade"]["notes"], json!(2));
    let rows = dry_payload["cascade"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    for row in rows {
        for key in [
            "path", "line", "block_id", "text", "lane", "project", "gmail",
            "ref",
        ] {
            assert!(row.get(key).is_some(), "cascade row needs {key}:\n{row}");
        }
    }
    let kid_prj = rows.iter().find(|row| row["block_id"] == "prj").unwrap();
    assert_eq!(kid_prj["project"], json!(true));
    assert_eq!(kid_prj["path"], json!("Kid.md"));
    // write_images pin the exact bytes with sha256.
    for image in dry_payload["write_images"].as_array().unwrap() {
        assert_eq!(image["before_sha256"].as_str().unwrap().len(), 64);
        assert_eq!(image["after_sha256"].as_str().unwrap().len(), 64);
    }
    let alpha = fs::read_to_string(vault.join("Alpha.md")).unwrap();
    assert!(alpha.contains("status: canceled"), "{alpha}");
    assert!(
        alpha.contains(
            "- [-] #task Ship alpha [closed_at:: 2026-12-06T12:00] \
             [cancelled:: 2026-12-06] ^prj\n"
        ),
        "{alpha}"
    );
}

#[test]
fn cancel_then_reopen_round_trip_restores_lanes() {
    let temp = TempDir::new("bob-cli-projects-cancel-roundtrip");
    let vault = tree_vault(&temp);

    let cancel = run_gesture(&vault, &temp, "cancel", &["Alpha", "-o"]);
    assert_success(&cancel);
    let out = stdout(&cancel);
    assert!(out.contains("⊘") && out.contains("takes"), "header:\n{out}");
    assert!(out.contains("bob projects reopen Alpha"), "hint:\n{out}");
    assert!(out.contains("Committed"), "footer:\n{out}");

    let alpha = fs::read_to_string(vault.join("Alpha.md")).unwrap();
    assert!(
        alpha.contains(
            "- [-] #task Review draft [closed_at:: 2026-12-06T12:00] \
             [cancelled:: 2026-12-06] ^d2\n"
        ),
        "{alpha}"
    );
    assert!(
        alpha.contains("📁 project canceled · [[Alpha#^prj|Alpha]] · was Next"),
        "{alpha}"
    );
    let kid = fs::read_to_string(vault.join("Kid.md")).unwrap();
    assert!(
        kid.contains("📁 parent project canceled · [[Alpha#^prj|Alpha]]"),
        "{kid}"
    );

    let reopen = run_gesture(&vault, &temp, "reopen", &["Alpha", "-o"]);
    assert_success(&reopen);
    let out = stdout(&reopen);
    assert!(
        out.contains("↺") && out.contains("restored"),
        "header:\n{out}"
    );

    let alpha = fs::read_to_string(vault.join("Alpha.md")).unwrap();
    assert!(alpha.contains("status: wip"), "{alpha}");
    assert!(alpha.contains("- [*] #task Review draft ^d2"), "{alpha}");
    assert!(alpha.contains("- [/] #task Polish draft ^d3"), "{alpha}");
    assert!(!alpha.contains("CANCEL LOG"), "{alpha}");
    assert!(!alpha.contains("[cancelled::"), "{alpha}");
    let kid = fs::read_to_string(vault.join("Kid.md")).unwrap();
    assert!(kid.contains("- [ ] #task Kid task ^k1"), "{kid}");

    // Idempotent: a second sync plans nothing.
    let mut sync = bob_command();
    let second = sync
        .arg("projects")
        .arg("sync")
        .arg("-o")
        .arg("--dry-run")
        .arg("-b")
        .arg(&vault)
        .env("BOB_DIR", &vault)
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(&temp))
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob projects sync --dry-run");
    assert_success(&second);
    assert!(
        stdout(&second).contains("current"),
        "{}",
        format_output(&second)
    );
}

fn run_gesture_at(
    vault: &Path,
    temp: &TempDir,
    action: &str,
    args: &[&str],
    now: &str,
) -> std::process::Output {
    gesture_cmd(vault, temp, action, args)
        .env("BOB_NOW", now)
        .output()
        .expect("run bob projects gesture")
}

/// The cascade's one minute beside every `[cancelled::]` it writes.
const CANCELLED: &str =
    "[closed_at:: 2026-12-06T12:00] [cancelled:: 2026-12-06]";

/// `bob projects cancel` stamps the `^prj`, every cascaded resident, and
/// the open sub-project `^prj` with the gesture's one minute, the same
/// minute as every Cancel Log entry; a recurring resident cancels in place
/// date-only. `bob projects reopen` strips the minute with the
/// `[cancelled::]` it removes; a row closed before the cancel, or
/// re-closed on its own after it, keeps its own minute.
#[test]
fn cancel_stamps_one_minute_that_reopen_strips() {
    let temp = TempDir::new("bob-cli-projects-cancel-closed-at");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Alpha.md"),
        concat!(
            "---\ntype: [[project]]\nstatus: wip\n---\n\n",
            "- [ ] #task Ship alpha ^prj\n\n",
            "- [ ] #task Write draft ^d1\n",
            "- [*] #task Review draft ^d2\n",
            "- [/] #task Polish draft ^d3\n",
            "- [x] #task Old task [closed_at:: 2026-12-05T09:15] \
             [completion:: 2026-12-05] ^d4\n",
            "- [ ] #task Weekly review [repeat:: every week] ^d5\n",
        ),
    );
    write_file(
        &vault.join("Kid.md"),
        "---\ntype: [[project]]\nstatus: wip\nparent: \"[[Alpha]]\"\n---\n\n- [ ] #task Kid work ^prj\n\n- [ ] #task Kid task ^k1\n",
    );
    write_blocked_tasks_settings(&vault);
    commit_all(&vault, "minute fixture");

    let (_, dry) =
        cancel_payload(&vault, &temp, &["Alpha", "-o", "-d", "-f", "json"]);
    let (cancel, real) =
        cancel_payload(&vault, &temp, &["Alpha", "-o", "-f", "json"]);
    assert_success(&cancel);
    assert_eq!(real["stamp"], json!("2026-12-06 12:00"));
    assert_eq!(dry["write_images"], real["write_images"]);
    assert_eq!(
        fs::read_to_string(vault.join("Alpha.md")).unwrap(),
        format!(
            "---\ntype: [[project]]\nstatus: canceled\n---\n\n\
             - [-] #task Ship alpha {CANCELLED} ^prj\n\n\
             - [-] #task Write draft {CANCELLED} ^d1\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-12-06 12:00* — 📁 project canceled · [[Alpha#^prj|Alpha]]\n\
             - [-] #task Review draft {CANCELLED} ^d2\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-12-06 12:00* — 📁 project canceled · [[Alpha#^prj|Alpha]] · was Next\n\
             - [-] #task Polish draft {CANCELLED} ^d3\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-12-06 12:00* — 📁 project canceled · [[Alpha#^prj|Alpha]] · was In Progress\n\
             - [x] #task Old task [closed_at:: 2026-12-05T09:15] [completion:: 2026-12-05] ^d4\n\
             - [-] #task Weekly review [repeat:: every week] [cancelled:: 2026-12-06] ^d5\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-12-06 12:00* — 📁 project canceled · [[Alpha#^prj|Alpha]]\n\
             \n## Projects\n\n> [!projects]\n>\n> - **Closed**\n>   - ❌ **[[Kid]]** — Kid work\n"
        )
    );
    assert_eq!(
        fs::read_to_string(vault.join("Kid.md")).unwrap(),
        format!(
            "---\ntype: [[project]]\nstatus: canceled\nparent: \"[[Alpha]]\"\n---\n\n\
             - [-] #task Kid work {CANCELLED} ^prj\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-12-06 12:00* — 📁 parent project canceled · [[Alpha#^prj|Alpha]]\n\n\
             - [-] #task Kid task {CANCELLED} ^k1\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-12-06 12:00* — 📁 project canceled · [[Kid#^prj|Kid]]\n"
        )
    );
    assert_eq!(task_instant_lints(&vault, NOW), Vec::<Value>::new());

    // `^d1` is completed on its own after the cancel, with its own minute.
    let alpha = fs::read_to_string(vault.join("Alpha.md")).unwrap();
    write_file(
        &vault.join("Alpha.md"),
        &alpha.replace(
            &format!("- [-] #task Write draft {CANCELLED} ^d1"),
            "- [x] #task Write draft [closed_at:: 2026-12-06T13:05] \
             [completion:: 2026-12-06] ^d1",
        ),
    );
    commit_all(&vault, "complete d1 on its own");

    let reopen = run_gesture_at(
        &vault,
        &temp,
        "reopen",
        &["Alpha", "-o"],
        "2026-12-06 14:30:00",
    );
    assert_success(&reopen);
    let out = stdout(&reopen);
    assert!(out.contains("[*] Review draft\n"), "{out}");
    assert!(
        !out.contains("[closed_at::"),
        "the report drops the minute:\n{out}"
    );
    assert_eq!(
        fs::read_to_string(vault.join("Alpha.md")).unwrap(),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n\
         - [ ] #task Ship alpha #hide ^prj\n\n\
         - [x] #task Write draft [closed_at:: 2026-12-06T13:05] [completion:: 2026-12-06] ^d1\n\
         \t- ❌ **CANCEL LOG**\n\
         \t\t- *2026-12-06 12:00* — 📁 project canceled · [[Alpha#^prj|Alpha]]\n\
         - [*] #task Review draft ^d2\n\
         - [/] #task Polish draft ^d3\n\
         - [x] #task Old task [closed_at:: 2026-12-05T09:15] [completion:: 2026-12-05] ^d4\n\
         - [ ] #task Weekly review [repeat:: every week] ^d5\n\
         \n## Projects\n\n> [!projects]\n>\n> - **[[Kid]]** — Kid work\n"
    );
    assert_eq!(
        fs::read_to_string(vault.join("Kid.md")).unwrap(),
        "---\ntype: [[project]]\nstatus: wip\nparent: \"[[Alpha]]\"\n---\n\n\
         - [ ] #task Kid work #hide ^prj\n\n\
         - [ ] #task Kid task ^k1\n"
    );
    assert_eq!(task_instant_lints(&vault, NOW), Vec::<Value>::new());
}

#[test]
fn cancel_reason_stays_on_prj_through_reopen() {
    let temp = TempDir::new("bob-cli-projects-cancel-reason");
    let vault = tree_vault(&temp);

    let cancel = run_gesture(
        &vault,
        &temp,
        "cancel",
        &["Alpha", "-o", "-r", "Superseded"],
    );
    assert_success(&cancel);
    let alpha = fs::read_to_string(vault.join("Alpha.md")).unwrap();
    assert!(alpha.contains("— Superseded"), "{alpha}");

    let reopen = run_gesture(&vault, &temp, "reopen", &["Alpha", "-o"]);
    assert_success(&reopen);
    let alpha = fs::read_to_string(vault.join("Alpha.md")).unwrap();
    assert!(alpha.contains("- [ ] #task Ship alpha"), "{alpha}");
    assert!(
        alpha.contains("— Superseded"),
        "own reason survives reopen:\n{alpha}"
    );
    assert!(!alpha.contains("📁 project canceled"), "{alpha}");
}

#[test]
fn gesture_refusals_write_nothing() {
    let temp = TempDir::new("bob-cli-projects-cancel-refusals");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Alpha.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Ship alpha ^prj\n\n- [ ] #task Work ^w1\n",
    );
    // Ambiguous stem: two notes share one basename.
    write_file(
        &vault.join("sub/Kid.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Kid work ^prj\n",
    );
    write_file(
        &vault.join("other/Kid.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Other kid work ^prj\n",
    );
    // Not a project note, and a note with no ^prj.
    write_file(&vault.join("Note.md"), "Just prose.\n");
    write_file(
        &vault.join("NoPrj.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Work ^w1\n",
    );
    // Recurring root refuses.
    write_file(
        &vault.join("Loop.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Loop work [repeat:: 1w] ^prj\n",
    );
    commit_all(&vault, "refusal fixtures");
    let before = head_commit(&vault);

    let cases = [
        ("Nope", "invalid_project_root"),
        ("Kid", "ambiguous_project"),
        ("Note", "not_a_project_note"),
        ("NoPrj", "missing_project_task"),
        ("Loop", "recurring_project_task"),
    ];
    for (target, code) in cases {
        let (output, payload) =
            cancel_payload(&vault, &temp, &[target, "-o", "-f", "json"]);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{target}:\n{}",
            format_output(&output)
        );
        assert_eq!(payload["ok"], false);
        assert_eq!(
            payload["refusal"]["code"],
            json!(code),
            "{target}:\n{payload}"
        );
        assert_eq!(payload["commit"], Value::Null);
        assert!(payload["write_images"].as_array().unwrap().is_empty());
        assert_eq!(head_commit(&vault), before, "{target} wrote");
    }
    // Cancel from Done refuses: reopen first.
    write_file(
        &vault.join("Done.md"),
        "---\ntype: [[project]]\nstatus: done\n---\n\n- [x] #task Done work ^prj\n",
    );
    commit_all(&vault, "done fixture");
    let before = head_commit(&vault);
    let (output, payload) =
        cancel_payload(&vault, &temp, &["Done", "-o", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert_eq!(payload["refusal"]["code"], json!("invalid_project_root"));
    assert_eq!(head_commit(&vault), before);
}

#[test]
fn gesture_no_ops_exit_zero() {
    let temp = TempDir::new("bob-cli-projects-cancel-noops");
    let vault = tree_vault(&temp);

    let cancel =
        run_gesture(&vault, &temp, "cancel", &["Alpha", "-o", "-f", "json"]);
    assert_success(&cancel);
    let committed = head_commit(&vault);

    // Canceling again is a no-op.
    let again =
        run_gesture(&vault, &temp, "cancel", &["Alpha", "-o", "-f", "json"]);
    assert_success(&again);
    let payload = json_output(&again);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["commit"], Value::Null);
    assert_eq!(head_commit(&vault), committed);

    let reopen = run_gesture(&vault, &temp, "reopen", &["Alpha", "-o"]);
    assert_success(&reopen);
    // Reopening twice is a no-op.
    let open = run_gesture(&vault, &temp, "reopen", &["Alpha", "-o"]);
    assert_success(&open);
    assert!(
        stdout(&open).contains("already open"),
        "{}",
        format_output(&open)
    );
}

#[test]
fn reopen_from_done_is_allowed() {
    let temp = TempDir::new("bob-cli-projects-reopen-done");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Done.md"),
        "---\ntype: [[project]]\nstatus: done\n---\n\n- [x] #task Done work [completion:: 2026-12-01] ^prj\n",
    );
    commit_all(&vault, "done fixture");

    let output =
        run_gesture(&vault, &temp, "reopen", &["Done", "-o", "-f", "json"]);
    assert_success(&output);
    let payload = json_output(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["project"]["from"], json!("done"));
    assert_eq!(payload["project"]["to"], json!("wip"));
    let done = fs::read_to_string(vault.join("Done.md")).unwrap();
    assert!(done.contains("status: wip"), "{done}");
    assert!(done.contains("- [ ] #task Done work ^prj"), "{done}");
    assert!(!done.contains("[completion::"), "{done}");
}

#[test]
fn reopen_derives_blocked_prj() {
    let temp = TempDir::new("bob-cli-projects-reopen-blocked");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Blocker.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Hold the door [id:: blk__door] ^door\n",
    );
    write_file(
        &vault.join("Gated.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Ship gated [dependsOn:: blk__door] ^prj\n\n- [ ] #task Gated work ^g1\n- [*] #task Next gated work ^g2\n",
    );
    write_file(
        &vault.join("GatedKid.md"),
        "---\ntype: [[project]]\nstatus: wip\nparent: \"[[Gated]]\"\n---\n\n- [ ] #task Kid ships ^prj\n\n- [ ] #task Kid work ^k1\n",
    );
    write_file(&vault.join("2026/20261206.md"), "## Pomodoros\n");
    write_blocked_tasks_settings(&vault);
    commit_all(&vault, "blocked fixture");

    // Before the cancel, reconcile has already blocked the residents and the
    // sub-project through the project prerequisite, and sync has hidden the
    // blocked projects and written the catalog.
    for args in [["task", "reconcile"], ["projects", "sync"]] {
        let settled = bob_command()
            .args(args)
            .arg("-b")
            .arg(&vault)
            .env("BOB_DIR", &vault)
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&temp))
            .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(&temp))
            .env("BOB_NOW", NOW)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .output()
            .expect("settle the fixture");
        assert_success(&settled);
    }
    let blocked_gated = fs::read_to_string(vault.join("Gated.md")).unwrap();
    let blocked_kid = fs::read_to_string(vault.join("GatedKid.md")).unwrap();

    let cancel =
        run_gesture(&vault, &temp, "cancel", &["Gated", "-o", "-f", "json"]);
    assert_success(&cancel);
    let gated = fs::read_to_string(vault.join("Gated.md")).unwrap();
    assert!(gated.contains("status: canceled"), "{gated}");

    let reopen = run_gesture(&vault, &temp, "reopen", &["Gated", "-o"]);
    assert_success(&reopen);
    let gated = fs::read_to_string(vault.join("Gated.md")).unwrap();
    assert!(gated.contains("- [?] #task Ship gated"), "{gated}");
    // Restore re-derives project blocking in the same pass even though the
    // frontmatter only flips back to `wip` later in that pass: residents
    // and the sub-project come back exactly as reconcile had them.
    assert!(
        gated.contains("- [?] #task Gated work #prj_is_blocked ^g1"),
        "{gated}"
    );
    assert!(
        gated.contains("- [?] #task Next gated work #prj_is_blocked ^g2"),
        "lane tail drops under Blocked:\n{gated}"
    );
    let kid = fs::read_to_string(vault.join("GatedKid.md")).unwrap();
    assert!(kid.contains("status: wip"), "{kid}");
    // The cascade strips the tag and restore re-adds it before `^prj`, so
    // only its order next to sync's `#hide` may differ from the baseline.
    let kid_prj = kid
        .lines()
        .find(|line| line.ends_with("^prj"))
        .expect("kid ^prj line");
    assert!(kid_prj.starts_with("- [?] #task Kid ships "), "{kid}");
    assert!(kid_prj.contains("#prj_is_blocked"), "{kid}");
    assert!(kid_prj.contains("#hide"), "{kid}");
    assert!(
        kid.contains("- [?] #task Kid work #prj_is_blocked ^k1"),
        "{kid}"
    );
    assert_eq!(gated, blocked_gated, "round trip is exact");
    let without_prj = |text: &str| {
        text.lines()
            .filter(|line| !line.ends_with("^prj"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(without_prj(&kid), without_prj(&blocked_kid), "{kid}");
}
