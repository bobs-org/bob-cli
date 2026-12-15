//! Guarded projects sync: lifecycle plus `## Projects` catalogs.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

const NOW: &str = "2026-07-10 12:00:00";

fn online_vault(temp: &TempDir) -> std::path::PathBuf {
    let (vault, _remote, _peer) = init_vault_sync_pair(temp);
    vault
}

fn commit_all(vault: &Path, message: &str) {
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", message]);
    git_in(vault, ["push", "-q"]);
}

fn sync_cmd(
    vault: &Path,
    temp: &TempDir,
    args: &[&str],
    now: &str,
) -> std::process::Command {
    let mut cmd = bob_command();
    cmd.arg("projects").arg("sync");
    for arg in args {
        cmd.arg(arg);
    }
    cmd.arg("-b").arg(vault);
    cmd.env("BOB_DIR", vault)
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(temp))
        .env("BOB_NOW", now)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1");
    cmd
}

fn run_sync(
    vault: &Path,
    temp: &TempDir,
    args: &[&str],
    now: &str,
) -> std::process::Output {
    sync_cmd(vault, temp, args, now)
        .output()
        .expect("run bob projects sync")
}

fn json_output(output: &std::process::Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!(
            "one JSON envelope expected ({error}):\n{}",
            format_output(output)
        )
    })
}

fn head(vault: &Path) -> String {
    stdout(&git_in(vault, ["rev-parse", "HEAD"]))
        .trim()
        .to_string()
}

fn commits_since(vault: &Path, base: &str) -> usize {
    stdout(&git_in(
        vault,
        ["rev-list", "--count", &format!("{base}..HEAD")],
    ))
    .trim()
    .parse()
    .expect("count")
}

fn project_note(status: &str, parent: Option<&str>, prj: &str) -> String {
    let parent_line = parent
        .map(|target| format!("parent: \"[[{target}]]\"\n"))
        .unwrap_or_default();
    format!(
        "---\ntype: [[project]]\nstatus: {status}\n{parent_line}---\n\n{prj}\n"
    )
}

#[test]
fn projects_sync_combines_lifecycle_catalog_and_legacy_removal_in_one_write() {
    let temp = TempDir::new("bob-cli-projects-combined");
    let vault = online_vault(&temp);
    // Parent has lifecycle work (status flip + surfacing) plus a legacy
    // marker that must retire into the generated catalog in the same write.
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [x] #task Ship parent #hide ^prj\n\t- 🧩 **Sub-projects:** [[Kid]]\n\nUnrelated prose.\n\n- [x] #task Log entry\n",
    );
    write_file(
        &vault.join("Kid.md"),
        &project_note("wip", Some("Parent"), "- [ ] #task Kid work ^prj\n"),
    );
    commit_all(&vault, "combined fixture");

    let base = head(&vault);
    let dry = run_sync(&vault, &temp, &["-d"], NOW);
    assert_success(&dry);
    let dry_out = stdout(&dry);
    assert!(
        dry_out.contains("Parent") && dry_out.contains("dry run:"),
        "dry run must name the host and report the count:\n{}",
        format_output(&dry)
    );
    assert!(
        dry_out.contains("@@") && dry_out.contains("## Projects"),
        "dry run must show the unified catalog diff:\n{}",
        format_output(&dry)
    );

    let applied = run_sync(&vault, &temp, &[], NOW);
    assert_success(&applied);
    assert_eq!(commits_since(&vault, &base), 1, "one scoped commit");
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(parent.contains("status: done"), "{parent}");
    assert!(!parent.contains("Sub-projects:"), "{parent}");
    assert!(parent.contains("## Projects"), "{parent}");
    assert!(parent.contains("[[Kid]]"), "{parent}");
    assert!(parent.contains("Unrelated prose."), "{parent}");
    assert!(parent.contains("- [x] #task Log entry"), "{parent}");

    // Dry-run diffs equal the actual migration: rerunning the dry run after
    // the write is a no-op.
    let rerun_dry = run_sync(&vault, &temp, &["-d"], NOW);
    assert_success(&rerun_dry);
    assert!(
        !stdout(&rerun_dry).contains("@@"),
        "no-op dry run shows no diff:\n{}",
        format_output(&rerun_dry)
    );
    let rerun = run_sync(&vault, &temp, &[], NOW);
    assert_success(&rerun);
    assert_eq!(commits_since(&vault, &head(&vault)), 0);
}

#[test]
fn projects_sync_child_close_reopen_and_schedule_appear_in_parent_catalog() {
    let temp = TempDir::new("bob-cli-projects-child-states");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        &project_note("wip", None, "- [ ] #task Parent ^prj\n"),
    );
    write_file(
        &vault.join("Kid.md"),
        &project_note("wip", Some("Parent"), "- [ ] #task Kid ^prj\n"),
    );
    commit_all(&vault, "child states fixture");

    let first = run_sync(&vault, &temp, &[], NOW);
    assert_success(&first);
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(
        parent.contains("[[Kid]]") && !parent.contains("**Closed**"),
        "{parent}"
    );

    // Close the child: the same run must flip its row into Closed.
    write_file(
        &vault.join("Kid.md"),
        &project_note("wip", Some("Parent"), "- [x] #task Kid ^prj\n"),
    );
    commit_all(&vault, "close kid");
    let closed = run_sync(&vault, &temp, &[], NOW);
    assert_success(&closed);
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(
        parent.contains("**Closed**") && parent.contains("[[Kid]]"),
        "{parent}"
    );

    // A hand-deleted closed row returns on the next sync (derived ledger).
    // Re-read and delete the Kid row by hand.
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    let hand_deleted = parent
        .lines()
        .filter(|line| !line.contains("[[Kid]]"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(vault.join("Parent.md"), hand_deleted).unwrap();
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "hand prune closed row"]);
    git_in(&vault, ["push", "-q"]);
    let restored = run_sync(&vault, &temp, &[], NOW);
    assert_success(&restored);
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(
        parent.contains("[[Kid]]"),
        "closed row must return:\n{parent}"
    );
}

#[test]
fn projects_sync_maintains_area_and_terminal_hosts_and_warns_safely() {
    let temp = TempDir::new("bob-cli-projects-hosts");
    let vault = online_vault(&temp);
    write_file(&vault.join("Area.md"), "---\ntype: [[area]]\n---\n# Area\n");
    write_file(
        &vault.join("Kid.md"),
        &project_note("wip", Some("Area"), "- [ ] #task Kid ^prj\n"),
    );
    write_file(
        &vault.join("Old.md"),
        &project_note(
            "done",
            None,
            "- [x] #task Old work [completion:: 2026-07-09] ^prj\n",
        ),
    );
    write_file(
        &vault.join("Grandkid.md"),
        &project_note(
            "done",
            Some("Old"),
            "- [x] #task Grand work [completion:: 2026-07-10] ^prj\n",
        ),
    );
    // A valid parent with only a warning child keeps its ^prj hidden, and
    // an invalid lifecycle host still gets safe catalog maintenance.
    write_file(
        &vault.join("Broken.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Broken parent #hide ^prj\n",
    );
    write_file(
        &vault.join("WarnKid.md"),
        "---\ntype: [[project]]\nstatus: wip\nparent: \"[[Broken]]\"\n---\n- [ ] #task No prj here\n",
    );
    write_file(
        &vault.join("Invalid.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task A ^prj\n- [ ] #task B ^prj\n",
    );
    write_file(
        &vault.join("InvalidKid.md"),
        &project_note("wip", Some("Invalid"), "- [ ] #task Kid ^prj\n"),
    );
    commit_all(&vault, "hosts fixture");

    let output = run_sync(&vault, &temp, &[], NOW);
    // Invalid lifecycle is a scan error, so the run exits 1 even though
    // healthy catalogs commit.
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let area = fs::read_to_string(vault.join("Area.md")).unwrap();
    assert!(
        area.contains("## Projects") && area.contains("[[Kid]]"),
        "{area}"
    );
    let old = fs::read_to_string(vault.join("Old.md")).unwrap();
    assert!(old.contains("[[Grandkid]]"), "{old}");
    let broken = fs::read_to_string(vault.join("Broken.md")).unwrap();
    assert!(broken.contains("## Projects"), "{broken}");
    // The parent of a warning child keeps its ^prj hidden.
    assert!(broken.contains("#hide"), "{broken}");
    let invalid = fs::read_to_string(vault.join("Invalid.md")).unwrap();
    assert!(
        invalid.contains("## Projects") && invalid.contains("[[InvalidKid]]"),
        "invalid lifecycle hosts still get catalogs:\n{invalid}"
    );
}

#[test]
fn projects_sync_exact_and_ambiguous_membership_drive_catalog_and_hide() {
    let temp = TempDir::new("bob-cli-projects-membership");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        &project_note("wip", None, "- [ ] #task Parent ^prj\n"),
    );
    write_file(
        &vault.join("docs").join("Other.md"),
        &project_note("wip", None, "- [ ] #task Other ^prj\n"),
    );
    write_file(
        &vault.join("sub").join("Kid.md"),
        &project_note("wip", Some("docs/Other"), "- [ ] #task Kid ^prj\n"),
    );
    // Ambiguous basenames never become rows.
    write_file(
        &vault.join("a").join("Dup.md"),
        &project_note("wip", None, "- [ ] #task A ^prj\n"),
    );
    write_file(
        &vault.join("b").join("Dup.md"),
        &project_note("wip", None, "- [ ] #task B ^prj\n"),
    );
    write_file(
        &vault.join("Twin.md"),
        &project_note("wip", Some("Dup"), "- [ ] #task Twin ^prj\n"),
    );
    // Albums, notebooks, and archives never become project rows.
    write_file(
        &vault.join("Album.md"),
        "---\ntype: [[album]]\n---\n# Album\n",
    );
    commit_all(&vault, "membership fixture");

    let output = run_sync(&vault, &temp, &[], NOW);
    assert_success(&output);
    let other =
        fs::read_to_string(vault.join("docs").join("Other.md")).unwrap();
    assert!(
        other.contains("sub/Kid|Kid") || other.contains("[[Kid]]"),
        "{other}"
    );
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(!parent.contains("## Projects"), "{parent}");
    // Ambiguous parents resolve to nothing: no catalog, no hide flip.
    let twin = fs::read_to_string(vault.join("Twin.md")).unwrap();
    assert!(!twin.contains("## Projects"), "{twin}");
}

#[test]
fn projects_sync_damaged_host_keeps_bytes_while_healthy_hosts_commit() {
    let temp = TempDir::new("bob-cli-projects-damaged");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Good.md"),
        &project_note("wip", None, "- [ ] #task Good ^prj\n"),
    );
    write_file(
        &vault.join("GoodKid.md"),
        &project_note("wip", Some("Good"), "- [ ] #task Kid ^prj\n"),
    );
    write_file(
        &vault.join("Bad.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Bad ^prj\n\n## Projects\n\n> [!projects\n>\n> - **[[Kid]]** — Old.\n",
    );
    commit_all(&vault, "damaged fixture");
    let base = head(&vault);

    let output = run_sync(&vault, &temp, &[], NOW);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let out = stdout(&output);
    assert!(
        out.contains("Bad.md") && out.contains("projects_catalog_damaged"),
        "damage line must survive:\n{}",
        format_output(&output)
    );
    // Healthy hosts still commit exactly once.
    assert_eq!(commits_since(&vault, &base), 1);
    let good = fs::read_to_string(vault.join("Good.md")).unwrap();
    assert!(good.contains("[[GoodKid]]"), "{good}");
    // Damaged bytes are preserved exactly.
    let bad = fs::read_to_string(vault.join("Bad.md")).unwrap();
    assert!(bad.contains("> [!projects"), "{bad}");
}

#[test]
fn projects_sync_json_envelope_reports_events_and_noop_reruns() {
    let temp = TempDir::new("bob-cli-projects-json");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        &project_note(
            "wip",
            None,
            "- [ ] #task Parent [scheduled:: 2026-07-11] #hide ^prj\n",
        ),
    );
    write_file(
        &vault.join("Kid.md"),
        &project_note("wip", Some("Parent"), "- [ ] #task Kid ^prj\n"),
    );
    commit_all(&vault, "json fixture");

    let dry = run_sync(&vault, &temp, &["-f", "json", "-d"], NOW);
    assert_success(&dry);
    let payload = json_output(&dry);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["command"], "sync");
    assert_eq!(payload["dry_run"], true);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["next_boundary"], "2026-07-11T00:00:00Z");
    assert!(payload["commit"].is_null());
    assert!(payload["sync"].is_null());
    let changes = payload["changes"].as_array().unwrap();
    assert!(!changes.is_empty());
    assert!(changes.iter().all(|change| change.get("diff").is_some()));
    let events = payload["events"].as_array().unwrap();
    assert!(events.iter().any(|event| event["kind"] == "catalog_written"
        || event["kind"] == "catalog_updated"));

    let applied = run_sync(&vault, &temp, &["-f", "json"], NOW);
    assert_success(&applied);
    let payload = json_output(&applied);
    assert_eq!(payload["dry_run"], false);
    assert!(payload["commit"].is_object());
    assert!(payload["sync"].is_object());
    assert!(payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|change| change.get("diff").is_none()));

    // No-op reruns produce no edits and no commit.
    let rerun = run_sync(&vault, &temp, &["-f", "json"], NOW);
    assert_success(&rerun);
    let payload = json_output(&rerun);
    assert!(payload["changes"].as_array().unwrap().is_empty());
    assert!(payload["commit"].is_null());
}

#[test]
fn projects_sync_dry_run_needs_no_git_and_refusals_write_nothing() {
    // Dry runs work without a Git worktree.
    let temp = TempDir::new("bob-cli-projects-dry-nogit");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("Parent.md"),
        &project_note("wip", None, "- [ ] #task Parent ^prj\n"),
    );
    write_file(
        &vault.join("Kid.md"),
        &project_note("wip", Some("Parent"), "- [ ] #task Kid ^prj\n"),
    );
    let before = fs::read_to_string(vault.join("Parent.md")).unwrap();
    let dry = bob_command()
        .args(["projects", "sync", "-d", "-b"])
        .arg(&vault)
        .env("BOB_NOW", NOW)
        .env("NO_COLOR", "1")
        .output()
        .expect("dry run without git");
    assert_success(&dry);
    assert_eq!(fs::read_to_string(vault.join("Parent.md")).unwrap(), before);

    // A real run without a Git worktree is a structured refusal.
    let real = bob_command()
        .args(["projects", "sync", "-b"])
        .arg(&vault)
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", NOW)
        .env("NO_COLOR", "1")
        .output()
        .expect("worktree refusal");
    assert_eq!(real.status.code(), Some(1));
    let payload: Value = serde_json::from_str(stdout(&real).trim())
        .unwrap_or_else(|_| {
            // Human mode still refuses with a structured stderr line.
            assert!(
                stderr(&real)
                    .contains("project sync writes require a Git worktree")
                    || stdout(&real)
                        .contains("project sync writes require a Git worktree"),
                "refusal must name the worktree:\n{}",
                format_output(&real)
            );
            serde_json::json!({"error": {"code": "not_a_worktree"}})
        });
    let code = payload
        .get("error")
        .and_then(|error| error.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("not_a_worktree");
    assert_eq!(code, "not_a_worktree");
    assert_eq!(fs::read_to_string(vault.join("Parent.md")).unwrap(), before);
}

#[test]
fn projects_sync_vault_mismatch_and_lock_contention_fail_closed() {
    let temp = TempDir::new("bob-cli-projects-failures");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    write_file(
        &vault.join("Parent.md"),
        &project_note("wip", None, "- [ ] #task Parent ^prj\n"),
    );
    write_file(
        &vault.join("Kid.md"),
        &project_note("wip", Some("Parent"), "- [ ] #task Kid ^prj\n"),
    );
    commit_all(&vault, "failure fixture");
    let before = fs::read_to_string(vault.join("Parent.md")).unwrap();

    // Wrong-vault writes refuse before locks, sync state, or Git changes.
    let mut wrong = bob_command();
    wrong.arg("projects").arg("sync");
    assert_vault_override_refused(&mut wrong, &vault);

    // Lock contention is a structured failure with no writes.
    use fs2::FileExt;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(vault_sync_lock_file(&temp))
        .unwrap();
    lock.lock_exclusive().unwrap();
    let output = sync_cmd(&vault, &temp, &[], NOW)
        .output()
        .expect("lock contention");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let payload = json_output(&{
        let mut cmd = sync_cmd(&vault, &temp, &["-f", "json"], NOW);
        cmd.output().expect("lock contention json")
    });
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"]["code"], "lock_busy");
    drop(lock);
    assert_eq!(fs::read_to_string(vault.join("Parent.md")).unwrap(), before);
}

#[test]
fn unreachable_remote_yields_sync_failed_with_network_kind() {
    let temp = TempDir::new("bob-cli-projects-offline");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    git_in(
        &vault,
        [
            "remote",
            "set-url",
            "origin",
            "https://nonexistent.invalid/test.git",
        ],
    );
    let output = sync_cmd(&vault, &temp, &["-f", "json"], NOW)
        .output()
        .expect("offline projects sync");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let payload = json_output(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"]["code"], "sync_failed");
    assert_eq!(payload["error"]["kind"], "network");
    assert!(
        payload["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("the vault remote is unreachable"),
        "{}",
        payload["error"]
    );
}

#[test]
fn projects_sync_dry_run_reports_prj_spacing_line_and_summary() {
    let temp = TempDir::new("bob-cli-projects-spacing-dry");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Flush.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task Ship ^prj\n",
    );
    commit_all(&vault, "flush fixture");

    let dry = run_sync(&vault, &temp, &["-d"], NOW);
    assert_success(&dry);
    let out = stdout(&dry);
    assert!(
        out.contains("would add blank line above ^prj  property card spacing"),
        "dry run must name the spacing rule:\n{}",
        format_output(&dry)
    );
    assert_eq!(
        fs::read_to_string(vault.join("Flush.md")).unwrap(),
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task Ship ^prj\n"
    );
}

#[test]
fn projects_sync_json_reports_prj_spacing_event() {
    let temp = TempDir::new("bob-cli-projects-spacing-json");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Flush.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task Ship ^prj\n",
    );
    commit_all(&vault, "flush fixture");

    let dry = run_sync(&vault, &temp, &["-f", "json", "-d"], NOW);
    assert_success(&dry);
    let payload = json_output(&dry);
    let events = payload["events"].as_array().unwrap();
    assert!(
        events.iter().any(|event| {
            event["kind"] == "prj_spacing" && event["project"] == "Flush"
        }),
        "json dry run must emit prj_spacing:\n{payload}"
    );
}

#[test]
fn projects_sync_writes_blank_line_above_flush_prj_in_one_commit() {
    let temp = TempDir::new("bob-cli-projects-spacing-live");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Flush.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task Ship ^prj\n",
    );
    commit_all(&vault, "flush fixture");
    let base = head(&vault);

    let applied = run_sync(&vault, &temp, &[], NOW);
    assert_success(&applied);
    assert_eq!(commits_since(&vault, &base), 1, "one scoped commit");
    assert_eq!(
        fs::read_to_string(vault.join("Flush.md")).unwrap(),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Ship ^prj\n"
    );
    let applied_out = stdout(&applied);
    assert!(
        applied_out
            .contains("added blank line above ^prj  property card spacing"),
        "live run must report the write:\n{}",
        format_output(&applied)
    );
    assert!(
        applied_out.contains("1 ^prj lines spaced"),
        "live run must include the spacing summary:\n{}",
        format_output(&applied)
    );

    let rerun = run_sync(&vault, &temp, &[], NOW);
    assert_success(&rerun);
    assert_eq!(
        commits_since(&vault, &base),
        1,
        "rerun must not commit again"
    );
}

#[test]
fn projects_sync_cascade_hand_edited_prj_cancels_open_work() {
    let temp = TempDir::new("bob-cli-projects-cascade");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [-] #task Parent project ^prj\n- [ ] #task Draft copy ^draft\n- [*] #task Next work ^next\n",
    );
    write_file(
        &vault.join("Child.md"),
        &project_note(
            "wip",
            Some("Parent"),
            "- [ ] #task Child project ^prj\n- [ ] #task Child work ^child\n",
        ),
    );
    commit_all(&vault, "cascade fixture");

    let dry = run_sync(&vault, &temp, &["-f", "json", "-d"], NOW);
    assert_success(&dry);
    let payload = json_output(&dry);
    let events = payload["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "cascade_canceled"
                && event["project"] == "Parent"),
        "dry run must emit cascade_canceled:\n{payload}"
    );

    let applied = run_sync(&vault, &temp, &[], NOW);
    assert_success(&applied);
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(parent.contains("status: canceled"), "{parent}");
    assert!(
        parent.contains(
            "- [-] #task Draft copy [closed_at:: 2026-07-10T12:00] \
             [cancelled:: 2026-07-10] ^draft\n"
        ),
        "{parent}"
    );
    assert!(
        parent.contains("📁 project canceled · [[Parent#^prj|Parent]]"),
        "{parent}"
    );
    assert!(parent.contains("· was Next"), "{parent}");
    let child = fs::read_to_string(vault.join("Child.md")).unwrap();
    assert!(child.contains("status: canceled"), "{child}");
    assert!(
        child.contains("📁 parent project canceled · [[Parent#^prj|Parent]]"),
        "{child}"
    );
    assert!(
        child.contains("📁 project canceled · [[Child#^prj|Child]]"),
        "{child}"
    );
    let out = stdout(&applied);
    assert!(
        out.contains("⊘") && out.contains("took 4 open tasks with it"),
        "human must report the cascade:\n{}",
        format_output(&applied)
    );
}

/// A `^prj` cancelled in Obsidian at 09:05 cascades when a later sync
/// runs: that run is the moment its members are cancelled, so every
/// cascaded row carries the sync's minute, the same as its Cancel Log
/// stamp, while the `^prj` keeps the minute its own close wrote.
#[test]
fn projects_sync_cascade_stamps_the_sync_minute() {
    let temp = TempDir::new("bob-cli-projects-cascade-minute");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n\
         - [-] #task Parent project [closed_at:: 2026-07-10T09:05] \
         [cancelled:: 2026-07-10] ^prj\n\
         - [ ] #task Draft copy ^draft\n\
         - [*] #task Next work ^next\n",
    );
    write_file(
        &vault.join("Child.md"),
        &project_note(
            "wip",
            Some("Parent"),
            "- [ ] #task Child project ^prj\n- [ ] #task Child work ^child\n",
        ),
    );
    write_blocked_tasks_settings(&vault);
    commit_all(&vault, "cascade fixture");

    let applied = run_sync(&vault, &temp, &[], NOW);
    assert_success(&applied);
    let cancelled = "[closed_at:: 2026-07-10T12:00] [cancelled:: 2026-07-10]";
    assert_eq!(
        fs::read_to_string(vault.join("Parent.md")).unwrap(),
        format!(
            "---\ntype: [[project]]\nstatus: canceled\n---\n\n\
             - [-] #task Parent project [closed_at:: 2026-07-10T09:05] \
             [cancelled:: 2026-07-10] ^prj\n\
             - [-] #task Draft copy {cancelled} ^draft\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-07-10 12:00* — 📁 project canceled · [[Parent#^prj|Parent]]\n\
             - [-] #task Next work {cancelled} ^next\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-07-10 12:00* — 📁 project canceled · [[Parent#^prj|Parent]] · was Next\n\
             \n## Projects\n\n> [!projects]\n>\n> - **Closed**\n>   - ❌ **[[Child]]** — Child project\n"
        )
    );
    assert_eq!(
        fs::read_to_string(vault.join("Child.md")).unwrap(),
        format!(
            "---\ntype: [[project]]\nstatus: canceled\nparent: \"[[Parent]]\"\n---\n\n\
             - [-] #task Child project {cancelled} ^prj\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-07-10 12:00* — 📁 parent project canceled · [[Parent#^prj|Parent]]\n\
             - [-] #task Child work {cancelled} ^child\n\
             \t- ❌ **CANCEL LOG**\n\
             \t\t- *2026-07-10 12:00* — 📁 project canceled · [[Child#^prj|Child]]\n\n"
        )
    );
    assert_eq!(task_instant_lints(&vault, NOW), Vec::<Value>::new());
}

#[test]
fn projects_sync_second_run_after_cascade_is_noop() {
    let temp = TempDir::new("bob-cli-projects-cascade-noop");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [-] #task Parent ^prj\n- [ ] #task Work ^work\n",
    );
    commit_all(&vault, "cascade fixture");
    let first = run_sync(&vault, &temp, &[], NOW);
    assert_success(&first);
    let base = head(&vault);

    let second = run_sync(&vault, &temp, &[], NOW);
    assert_success(&second);
    assert_eq!(
        commits_since(&vault, &base),
        0,
        "second run must not commit"
    );
    let payload = json_output(&run_sync(&vault, &temp, &["-f", "json"], NOW));
    assert!(
        payload["changes"].as_array().unwrap().is_empty(),
        "second run must plan nothing:\n{payload}"
    );
}

#[test]
fn projects_sync_rescued_child_is_not_recanceled() {
    let temp = TempDir::new("bob-cli-projects-cascade-rescue");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [-] #task Parent ^prj\n- [ ] #task Draft ^draft\n",
    );
    commit_all(&vault, "cascade fixture");
    let first = run_sync(&vault, &temp, &[], NOW);
    assert_success(&first);

    // Rescue the child by hand while the project stays canceled.
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    let rescued = parent.replacen("- [-] #task Draft", "- [ ] #task Draft", 1);
    write_file(&vault.join("Parent.md"), &rescued);
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "rescue child"]);
    git_in(&vault, ["push", "-q"]);

    let second = run_sync(&vault, &temp, &["-f", "json"], NOW);
    assert_success(&second);
    let payload = json_output(&second);
    let events = payload["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "cascade_cleared"),
        "rescue must clear residue, not recascade:\n{payload}"
    );
    assert!(
        !events
            .iter()
            .any(|event| event["kind"] == "cascade_canceled"),
        "fires once: no second cascade:\n{payload}"
    );
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(parent.contains("- [ ] #task Draft ^draft"), "{parent}");
    assert!(
        !parent.contains("📁 project canceled · [[Parent"),
        "{parent}"
    );
}

#[test]
fn projects_sync_hand_reopened_prj_restores() {
    let temp = TempDir::new("bob-cli-projects-cascade-restore");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [-] #task Parent ^prj\n- [*] #task Next work ^next\n",
    );
    commit_all(&vault, "cascade fixture");
    let first = run_sync(&vault, &temp, &[], NOW);
    assert_success(&first);

    // Reopen the ^prj by hand; the next sync restores.
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    let reopened = parent.replacen(
        "- [-] #task Parent ^prj",
        "- [ ] #task Parent ^prj",
        1,
    );
    write_file(&vault.join("Parent.md"), &reopened);
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "reopen"]);
    git_in(&vault, ["push", "-q"]);

    let dry = run_sync(&vault, &temp, &["-f", "json", "-d"], NOW);
    assert_success(&dry);
    let payload = json_output(&dry);
    let events = payload["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "cascade_restored"),
        "reopen must restore:\n{payload}"
    );

    let second = run_sync(&vault, &temp, &[], NOW);
    assert_success(&second);
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(parent.contains("status: wip"), "{parent}");
    assert!(parent.contains("- [*] #task Next work ^next"), "{parent}");
    assert!(!parent.contains("CANCEL LOG"), "{parent}");
    let out = stdout(&second);
    assert!(
        out.contains("↺") && out.contains("restored"),
        "human must report the restore:\n{}",
        format_output(&second)
    );
}

#[test]
fn projects_sync_refused_tree_keeps_pending_and_exits_1() {
    let temp = TempDir::new("bob-cli-projects-cascade-refused");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [-] #task Parent ^prj\n- [ ] #task Work ^work\n",
    );
    write_file(
        &vault.join("Child.md"),
        "---\ntype: [[project]]\nstatus: wip\nparent: \"[[Parent]]\"\n---\n- [ ] #task No prj here\n",
    );
    commit_all(&vault, "refused fixture");

    let output = run_sync(&vault, &temp, &["-f", "json"], NOW);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let payload = json_output(&output);
    assert_eq!(payload["ok"], false);
    let events = payload["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "project_cancel_refused"),
        "refusal must emit project_cancel_refused:\n{payload}"
    );
    let parent = fs::read_to_string(vault.join("Parent.md")).unwrap();
    assert!(
        parent.contains("status: wip"),
        "pending status kept:\n{parent}"
    );
    assert!(
        !parent.contains("📁 project canceled"),
        "refused tree gets no cascade edits:\n{parent}"
    );
}

#[test]
fn projects_sync_descendants_compose_in_one_run() {
    let temp = TempDir::new("bob-cli-projects-cascade-tree");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [-] #task Parent ^prj\n- [ ] #task P work ^pwork\n",
    );
    write_file(
        &vault.join("Child.md"),
        &project_note(
            "wip",
            Some("Parent"),
            "- [ ] #task Child ^prj\n- [ ] #task C work ^cwork\n",
        ),
    );
    write_file(
        &vault.join("Grandchild.md"),
        &project_note(
            "wip",
            Some("Child"),
            "- [ ] #task Grandchild ^prj\n- [ ] #task G work ^gwork\n",
        ),
    );
    commit_all(&vault, "tree fixture");

    let applied = run_sync(&vault, &temp, &["-f", "json"], NOW);
    assert_success(&applied);
    let payload = json_output(&applied);
    let events = payload["events"].as_array().unwrap();
    let canceled = events
        .iter()
        .find(|event| event["kind"] == "cascade_canceled")
        .expect("one cascade event");
    assert_eq!(canceled["tasks"], 5, "{payload}");
    for name in ["Parent.md", "Child.md", "Grandchild.md"] {
        let contents = fs::read_to_string(vault.join(name)).unwrap();
        assert!(contents.contains("status: canceled"), "{name}:\n{contents}");
        assert!(contents.contains("📁"), "{name}:\n{contents}");
    }
}

#[test]
fn projects_sync_prunes_daily_link_keeping_note() {
    let temp = TempDir::new("bob-cli-projects-cascade-daily");
    let vault = online_vault(&temp);
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [-] #task Parent ^prj\n- [ ] #task Draft ^draft\n",
    );
    write_file(
        &vault.join("2026").join("20260710.md"),
        "## Pomodoros\n\n- [ ] Focus (0900-0930)\n  - [[Parent#^draft]]\n  - Keep this authored note\n",
    );
    commit_all(&vault, "daily fixture");

    let applied = run_sync(&vault, &temp, &[], NOW);
    assert_success(&applied);
    let daily =
        fs::read_to_string(vault.join("2026").join("20260710.md")).unwrap();
    assert!(!daily.contains("[[Parent#^draft]]"), "{daily}");
    assert!(daily.contains("Keep this authored note"), "{daily}");
}

#[test]
fn projects_sync_offline_skips_sync_and_commits() {
    let temp = TempDir::new("bob-cli-projects-offline");
    let vault = online_vault(&temp);
    git_in(
        &vault,
        [
            "remote",
            "set-url",
            "origin",
            "https://nonexistent.invalid/test.git",
        ],
    );
    write_file(
        &vault.join("Parent.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Parent ^prj\n- [ ] #task Work ^work\n",
    );
    write_file(
        &vault.join("Kid.md"),
        &project_note("wip", Some("Parent"), "- [ ] #task Kid ^prj\n"),
    );
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "offline fixture"]);

    // Online fails closed on the unreachable remote.
    let online = run_sync(&vault, &temp, &["-f", "json"], NOW);
    assert_eq!(online.status.code(), Some(1), "{}", format_output(&online));

    // Offline skips both sync cycles and commits locally.
    let offline = run_sync(&vault, &temp, &["-o", "-f", "json"], NOW);
    assert_success(&offline);
    let payload = json_output(&offline);
    assert_eq!(
        payload["sync"],
        serde_json::json!({"pre": "skipped", "post": "skipped"})
    );
}
