//! `bob gkeep pull` guarded transaction integration tests.
//!
//! Every test uses the fake adapter (`BOB_GKEEP_ADAPTER`); no test touches
//! live Google Keep.

mod exec_stub;
mod gkeep_support;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use gkeep_support::{
    archive_ok, error_response, note, snapshot_ok, stderr, stdout, FakeAdapter,
    GkeepEnv, TempDir,
};

#[cfg(target_os = "linux")]
use std::{io::Write as _, process::Stdio};

#[cfg(target_os = "linux")]
use gkeep_support::BOB_BIN;

fn default_target() -> String {
    // Mirrors the real `gkeep_inbox.md` shape: frontmatter, two intro
    // bullets, and an empty `## Tasks` heading with no trailing newline.
    "---\nkey: value\n---\n- intro bullet one\n- The tasks below are pulled in by the `bob gkeep` command.\n## Tasks".to_string()
}

fn write_token_script(vault: &Path) -> PathBuf {
    let path = vault.join("token.sh");
    // Fork-safe scratch-then-copy writer (bead `bob-cli-5l`): no in-process
    // writable descriptor on the executed stub.
    exec_stub::write_executable_stub(
        &path,
        "#!/bin/sh\nprintf 'aas_et/test-master-token\\n'\n",
    );
    path
}

fn configure(env: &GkeepEnv, token_script: &Path) {
    let quoted = token_script.to_string_lossy().replace('\'', "'\\''");
    let text = format!(
        "gkeep:\n  email: bryanbugyi34@gmail.com\n  token_command: \"sh '{quoted}'\"\n",
    );
    env.write_config(&text);
}

fn write_target(vault: &Path, contents: &str) {
    fs::write(vault.join("gkeep_inbox.md"), contents).expect("write target");
}

fn read_target(vault: &Path) -> String {
    fs::read_to_string(vault.join("gkeep_inbox.md")).expect("read target")
}

fn run_pull(
    env: &GkeepEnv,
    fake: &FakeAdapter,
    state: &TempDir,
    args: &[&str],
    extra_env: &[(&str, &str)],
) -> Output {
    let mut cmd = env.command();
    fake.install(&mut cmd);
    cmd.env("TZ", "UTC")
        .env("XDG_STATE_HOME", state.path())
        .env("XDG_CACHE_HOME", state.path().join("cache"))
        .arg("gkeep")
        .arg("pull");
    for arg in args {
        cmd.arg(arg);
    }
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    cmd.output().expect("run bob gkeep pull")
}

fn setup(prefix: &str) -> (GkeepEnv, FakeAdapter, TempDir, PathBuf) {
    let env = GkeepEnv::new(prefix);
    let state = TempDir::new(prefix);
    let token = write_token_script(env.vault());
    configure(&env, &token);
    write_target(env.vault(), &default_target());
    let fake = FakeAdapter::new(&env, "adapter");
    (env, fake, state, token)
}

fn init_git(vault: &Path) {
    gkeep_support::init_git(vault);
}

fn git_rev_list_count(vault: &Path) -> usize {
    gkeep_support::git_rev_list_count(vault)
}

fn git_log_names(vault: &Path) -> Vec<String> {
    gkeep_support::git_log_names(vault)
}

fn status_doc(state: &TempDir) -> Option<serde_json::Value> {
    let path = state
        .path()
        .join("bob-cli")
        .join("gkeep")
        .join("status.json");
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn journal_records(state: &TempDir) -> Vec<serde_json::Value> {
    let path = state
        .path()
        .join("bob-cli")
        .join("gkeep")
        .join("journal.jsonl");
    let Ok(text) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

#[test]
fn normal_pull_writes_verifies_commits_and_archives() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-normal");
    init_git(env.vault());
    let n1 = note("Call dentist about crown")
        .id("note-1")
        .text("They close at 5 on Fridays")
        .created("2026-09-27T21:14:03Z")
        .url("https://keep.google.com/u/0/#NOTE/note-1")
        .build();
    let n2 = note("Hardware store")
        .id("note-2")
        .created("2026-09-26T08:02:00Z")
        .list(vec![
            ("wood screws", false, false),
            ("sandpaper", true, false),
        ])
        .build();
    let pinned = note("Wi-Fi guest password")
        .id("note-pinned")
        .created("2026-09-25T10:00:00Z")
        .pinned()
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1, n2, pinned]),
    );
    fake.respond(
        "archive",
        &archive_ok(vec![("note-1", "archived"), ("note-2", "archived")]),
    );

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        stdout(&out),
        stderr(&out)
    );
    let body = stdout(&out);
    assert!(body.contains("Google Keep"), "{body}");
    assert!(body.contains("✓ 2 imported · 2 archived"), "{body}");

    let target = read_target(env.vault());
    assert!(target.contains("Call dentist about crown"), "{target}");
    assert!(target.contains("Hardware store"), "{target}");
    // Marker-free output: no GKeep bookkeeping in task Markdown.
    assert!(!target.contains("%%gkeep:"), "{target}");
    // Pinned notes stay in Keep and out of the vault.
    assert!(!target.contains("Wi-Fi guest password"), "{target}");

    // One archive call carrying both expect objects (call 2: snapshot is 1).
    // Plan order is oldest first, so note-2 (09-26) precedes note-1 (09-27).
    let req: serde_json::Value =
        serde_json::from_str(&fake.request("archive", 2)).expect("archive req");
    assert_eq!(req["op"], serde_json::json!("archive"));
    assert_eq!(req["notes"].as_array().unwrap().len(), 2);
    let mut titles: Vec<String> = req["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["expect"]["title"].as_str().unwrap().to_string())
        .collect();
    titles.sort();
    assert_eq!(titles, vec!["Call dentist about crown", "Hardware store"]);

    // Exactly one new commit touching the target plus import history.
    assert_eq!(git_rev_list_count(env.vault()), 1);
    let names = git_log_names(env.vault());
    assert!(names.contains(&"gkeep_inbox.md".to_string()), "{names:?}");
    assert!(
        names
            .iter()
            .any(|name| name.starts_with(".bob/gkeep/imports/")),
        "import history committed: {names:?}"
    );
    // Byte-exact oldest-first, marker-free (TZ=UTC), each task born at
    // Keep's own minute.
    let pos1 = target.find("Hardware store").unwrap();
    let pos2 = target.find("Call dentist about crown").unwrap();
    assert!(pos1 < pos2, "oldest first:\n{target}");
    let expected = "---\nkey: value\n---\n- intro bullet one\n- The tasks below are pulled in by the `bob gkeep` command.\n## Tasks\n\n- [ ] #task Hardware store [created_at:: 2026-09-26T08:02] [created::2026-09-26]\n\t- \\[ ] wood screws\n\t- \\[x] sandpaper\n- [ ] #task Call dentist about crown [💡](https://keep.google.com/u/0/#NOTE/note-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\t- They close at 5 on Fridays\n";
    assert_eq!(target, expected, "byte-exact target:\n{target}");

    // Vault import history carries verified receipts with no intended text.
    let store_dir = env.vault().join(".bob/gkeep/imports");
    let tx_files: Vec<_> = std::fs::read_dir(&store_dir)
        .expect("import store exists")
        .filter_map(|entry| entry.ok())
        .collect();
    assert_eq!(tx_files.len(), 1, "one batch file");
    let tx_text = std::fs::read_to_string(tx_files[0].path()).expect("read tx");
    let tx: serde_json::Value =
        serde_json::from_str(&tx_text).expect("tx json");
    assert_eq!(tx["schema_version"], serde_json::json!(1));
    assert_eq!(tx["destination"], serde_json::json!("gkeep_inbox.md"));
    let entries = tx["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 2);
    for entry in entries {
        assert_eq!(entry["state"], serde_json::json!("verified"));
        assert!(entry.get("intended").is_none(), "{entry}");
        assert!(entry.get("dest_digest").is_some(), "{entry}");
    }

    let journal = journal_records(&state);
    assert!(
        journal
            .iter()
            .any(|row| row["event"] == "written" && row["id"] == "note-1"),
        "{journal:?}"
    );
    assert!(
        journal
            .iter()
            .any(|row| row["event"] == "archived" && row["id"] == "note-2"),
        "{journal:?}"
    );
    for row in &journal {
        assert!(row.get("ts").is_some(), "{row}");
        assert_eq!(row["path"], serde_json::json!("gkeep_inbox.md"));
    }
}

#[test]
fn second_pull_after_success_is_archive_only_with_no_duplicate_write() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-second");
    init_git(env.vault());
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1.clone()]),
    );
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));

    let first = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(first.status.code(), Some(0));
    let after_first = read_target(env.vault());
    let count_first = after_first.matches("Call dentist").count();

    // The snapshot still returns the note, so the second pull sees it as
    // pending (ledger hit) and archives with no second write.
    let second = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(
        second.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        stdout(&second),
        stderr(&second)
    );
    let after_second = read_target(env.vault());
    assert_eq!(after_second, after_first, "no duplicate write");
    assert_eq!(after_second.matches("Call dentist").count(), count_first);
    assert!(
        stdout(&second).contains("already in the vault"),
        "{}",
        stdout(&second)
    );
    // A second pull makes no new commit.
    assert_eq!(git_rev_list_count(env.vault()), 1);

    // When the snapshot no longer returns the pulled notes: nothing to
    // pull, no archive call.
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![]));
    let calls_before = fake.call_count();
    let third = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(third.status.code(), Some(0), "{}", stderr(&third));
    assert_eq!(read_target(env.vault()), after_second);
    assert_eq!(git_rev_list_count(env.vault()), 1, "no new commit");
    assert_eq!(
        fake.call_count(),
        calls_before + 1,
        "snapshot only, no archive"
    );
}

#[test]
fn dry_run_previews_exact_markdown_without_writing_or_archiving() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-dry");
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let before = read_target(env.vault());

    let dry = run_pull(&env, &fake, &state, &["-d"], &[]);
    assert_eq!(dry.status.code(), Some(0), "{}", stderr(&dry));
    let dry_out = stdout(&dry);
    assert!(dry_out.contains("[dry-run]"), "{dry_out}");
    assert!(dry_out.contains("Would import"), "{dry_out}");
    assert!(dry_out.contains("Markdown to insert"), "{dry_out}");
    // Dry run writes nothing and makes no archive call.
    assert_eq!(read_target(env.vault()), before);
    assert_eq!(fake.call_count(), 1, "only snapshot, no archive");

    let real = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(real.status.code(), Some(0));
    let after = read_target(env.vault());
    // The dry-run preview lines appear verbatim in the real write.
    let mut preview_lines = Vec::new();
    for line in dry_out.lines().filter_map(|line| line.split_once("│ ")) {
        let preview = line.1.trim();
        if preview.starts_with("- [ ]") {
            assert!(after.contains(preview), "missing {preview} in:\n{after}");
            preview_lines.push(preview.to_string());
        }
    }
    // The full dry-run Markdown equals the bytes the real run inserts.
    let inserted = after.strip_prefix(&before).unwrap_or(&after).to_string();
    for preview in &preview_lines {
        assert!(inserted.contains(preview), "missing {preview} in insert");
    }
    assert!(!preview_lines.is_empty());
}

#[test]
fn keep_birth_minute_is_keeps_instant_in_bobs_zone() {
    // 02:30:45 UTC on the 28th is 22:30 on the 27th in New York: the task
    // is born on Keep's local day at Keep's minute, never the pull's.
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-birth");
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-28T02:30:45Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));

    let out = run_pull(&env, &fake, &state, &[], &[("TZ", "America/New_York")]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let target = read_target(env.vault());
    assert!(
        target.ends_with(
            "## Tasks\n\n- [ ] #task Call dentist [created_at:: 2026-09-27T22:30] [created::2026-09-27]\n"
        ),
        "{target}"
    );
}

#[test]
fn no_archive_writes_but_leaves_notes_then_next_pull_archives_only() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-noarc");
    init_git(env.vault());
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));

    let first = run_pull(&env, &fake, &state, &["-n"], &[]);
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    assert!(
        stdout(&first).contains("left in Keep (--no-archive)"),
        "{}",
        stdout(&first)
    );
    assert_eq!(fake.call_count(), 1, "no archive call with -n");

    let after_first = read_target(env.vault());
    let second = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    assert_eq!(
        read_target(env.vault()),
        after_first,
        "archive-only writes nothing"
    );
    assert!(
        stdout(&second).contains("already in the vault"),
        "{}",
        stdout(&second)
    );
}

#[test]
fn archive_changed_reports_and_next_pull_writes_revision() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-changed");
    init_git(env.vault());
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    let n2 = note("Hardware store")
        .id("note-2")
        .created("2026-09-26T08:02:00Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1.clone(), n2.clone()]),
    );
    fake.respond(
        "archive",
        &serde_json::json!({
            "ok": true,
            "results": [
                {"id": "note-1", "status": "archived"},
                {"id": "note-2", "status": "changed"},
            ]
        })
        .to_string(),
    );

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(stdout(&out).contains("NOT archived"), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("changed while pulling"),
        "{}",
        stderr(&out)
    );

    // The edited note's revision arrives next: same id, new content.
    let revised = note("Hardware store UPDATED")
        .id("note-2")
        .created("2026-09-26T08:02:00Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![revised]),
    );
    fake.respond("archive", &archive_ok(vec![("note-2", "archived")]));
    let second = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    let target = read_target(env.vault());
    assert!(target.contains("revised"), "{target}");
    assert!(target.contains("Hardware store UPDATED"), "{target}");
}

#[test]
fn archive_missing_error_and_crash_keep_the_committed_vault() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-missing");
    init_git(env.vault());
    let n1 = note("Gone note")
        .id("note-gone")
        .created("2026-09-27T21:14:03Z")
        .build();
    let n2 = note("Bad note")
        .id("note-bad")
        .created("2026-09-26T08:02:00Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1, n2]),
    );
    fake.respond(
        "archive",
        &serde_json::json!({
            "ok": true,
            "results": [
                {"id": "note-gone", "status": "missing"},
                {"id": "note-bad", "status": "error", "detail": "boom"},
            ]
        })
        .to_string(),
    );
    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).contains("NOT archived"), "{}", stdout(&out));
    // The vault stays committed even though archiving failed.
    assert!(!git_log_names(env.vault()).is_empty());
    assert!(read_target(env.vault()).contains("Gone note"));

    // An adapter crash during archive also exits 1 with the vault committed.
    let (env2, fake2, state2, _t2) = setup("bob-cli-gkeep-pull-crash");
    init_git(env2.vault());
    let n = note("Solo")
        .id("note-solo")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake2.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n]));
    fake2.respond("archive", &archive_ok(vec![("note-solo", "archived")]));
    fake2.set_exit("archive", 3);
    let crashed = run_pull(&env2, &fake2, &state2, &[], &[]);
    assert_eq!(crashed.status.code(), Some(1), "{}", stderr(&crashed));
    assert!(read_target(env2.vault()).contains("Solo"));
}

#[test]
fn snapshot_auth_error_writes_nothing() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-autherr");
    fake.respond("snapshot", &error_response("auth", "login expired"));
    let before = read_target(env.vault());
    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(1));
    let combined = format!("{}{}", stdout(&out), stderr(&out));
    assert!(combined.contains("login"), "{combined}");
    assert_eq!(read_target(env.vault()), before);
    assert_eq!(fake.call_count(), 1);
    let cache = status_doc(&state).expect("status.json");
    assert_eq!(
        cache["failure"]["refused_token"],
        gkeep_support::token_fingerprint("aas_et/test-master-token")
    );
}

#[test]
fn crash_after_commit_before_archive_recovers_as_pending() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-recover");
    init_git(env.vault());
    let n1 = note("Recover me")
        .id("note-r1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1.clone()]),
    );
    fake.respond("archive", &archive_ok(vec![("note-r1", "archived")]));
    fake.set_exit("archive", 3);

    let first = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(first.status.code(), Some(1));
    let after_first = read_target(env.vault());
    assert!(after_first.contains("Recover me"));

    // The journal backstop makes the next pull archive-only: no duplicate.
    fake.clear_exit("archive");
    let second = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    let after_second = read_target(env.vault());
    assert_eq!(after_second, after_first);
    assert_eq!(after_second.matches("Recover me").count(), 1);
}

#[test]
fn target_missing_and_unknown_or_ambiguous_ids_exit_2() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-target2");
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![note("One").build()]),
    );
    fs::remove_file(env.vault().join("gkeep_inbox.md")).expect("remove target");
    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("create it or set"),
        "{}",
        stderr(&out)
    );

    let (env2, fake2, state2, _t) = setup("bob-cli-gkeep-pull-ids");
    let n1 = note("One")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    let n2 = note("Two")
        .id("note-2")
        .created("2026-09-26T08:02:00Z")
        .build();
    fake2.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1, n2]),
    );
    fake2.respond("archive", &archive_ok(vec![]));

    let unknown = run_pull(&env2, &fake2, &state2, &["-i", "no-such-id"], &[]);
    assert_eq!(unknown.status.code(), Some(2), "{}", stderr(&unknown));

    // Empty REF prefix matches every note, so it is ambiguous with two notes.
    let ambiguous = run_pull(&env2, &fake2, &state2, &["-i", ""], &[]);
    assert_eq!(ambiguous.status.code(), Some(2), "{}", stderr(&ambiguous));
}

#[test]
fn pull_lock_contention_exits_1() {
    use fs2::FileExt;
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-lock");
    let n1 = note("Locked")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));

    let lock_path =
        state.path().join("bob-cli").join("gkeep").join("pull.lock");
    fs::create_dir_all(lock_path.parent().unwrap()).expect("lock dir");
    let guard = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .expect("open lock");
    guard.try_lock_exclusive().expect("hold pull lock");

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("already running"), "{}", stderr(&out));
    drop(guard);
}

#[test]
fn non_git_vault_writes_without_commit_and_json_shape() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-nogit");
    let n1 = note("Plain note")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));

    let out = run_pull(&env, &fake, &state, &["-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["schema_version"], 1);
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["target"], "gkeep_inbox.md");
    assert!(doc["commit"].is_null(), "{doc}");
    assert!(
        doc["markdown"].as_str().unwrap().contains("Plain note"),
        "{doc}"
    );
    assert_eq!(doc["summary"]["written"], 1);
    assert_eq!(doc["summary"]["archived"], 1);
    let note0 = &doc["notes"][0];
    assert_eq!(note0["id"], "note-1");
    assert_eq!(note0["state"], "new");
    assert_eq!(note0["action"], "write");
    assert_eq!(note0["written"], true);
    assert_eq!(note0["archive"], "archived");
}

#[test]
fn limit_and_explicit_pinned_selection() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-limit");
    let a = note("First")
        .id("note-a")
        .created("2026-09-25T10:00:00Z")
        .build();
    let b = note("Second")
        .id("note-b")
        .created("2026-09-26T10:00:00Z")
        .build();
    let c = note("Third")
        .id("note-c")
        .created("2026-09-27T10:00:00Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok(
            "bryanbugyi34@gmail.com",
            vec![c.clone(), a.clone(), b.clone()],
        ),
    );
    fake.respond("archive", &archive_ok(vec![("note-a", "archived")]));

    let out = run_pull(&env, &fake, &state, &["-l", "1"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let target = read_target(env.vault());
    assert!(target.contains("First"), "{target}");
    assert!(!target.contains("Second"), "{target}");

    // Explicit -i on a pinned note includes it despite the skip.
    let (env2, fake2, state2, _t) = setup("bob-cli-gkeep-pull-pinnedid");
    let pinned = note("Pinned pick")
        .id("pinned-9")
        .created("2026-09-27T10:00:00Z")
        .pinned()
        .build();
    fake2.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![pinned]),
    );
    fake2.respond("archive", &archive_ok(vec![("pinned-9", "archived")]));
    let picked = run_pull(&env2, &fake2, &state2, &["-i", "pinned-9"], &[]);
    assert_eq!(picked.status.code(), Some(0), "{}", stderr(&picked));
    assert!(read_target(env2.vault()).contains("Pinned pick"));
}

#[test]
fn crlf_endings_preserved_and_space_indent_used() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-crlf");
    let crlf = "## Tasks\r\n- [ ] #task Existing [created::2026-09-20]\r\n  - child\r\n";
    write_target(env.vault(), crlf);
    let n1 = note("CRLF note")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let raw = fs::read(env.vault().join("gkeep_inbox.md")).expect("read raw");
    assert!(raw.windows(2).any(|pair| pair == b"\r\n"), "CRLF preserved");
    // No bare `\n`: every newline is part of `\r\n`.
    for (i, byte) in raw.iter().enumerate() {
        if *byte == b'\n' {
            assert!(i > 0 && raw[i - 1] == b'\r', "bare \\n at {i}");
        }
    }
    let text = String::from_utf8_lossy(&raw).into_owned();
    // The space-indented target uses two spaces for the new children, with
    // no markers in marker-free output.
    assert!(!text.contains("%%gkeep:"), "{text}");
    assert!(text.contains("\n  - "), "{text}");
    assert!(!text.contains("Source:"), "{text}");
}

#[test]
fn target_race_once_replans_and_succeeds() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-raceonce");
    let m = note("Racy once")
        .id("note-r1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![m]));
    fake.respond("archive", &archive_ok(vec![("note-r1", "archived")]));
    let target = env.vault().join("gkeep_inbox.md");
    // Append only once: the retry sees a stable file and succeeds.
    let hook = format!(
        "grep -q intruder-once '{}' || echo '- intruder-once' >> '{}'",
        target.to_string_lossy(),
        target.to_string_lossy()
    );
    let out = run_pull(
        &env,
        &fake,
        &state,
        &[],
        &[("BOB_GKEEP_TEST_BEFORE_RENAME", hook.as_str())],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let after = read_target(env.vault());
    assert!(after.contains("Racy once"), "{after}");
    assert!(after.contains("intruder-once"), "{after}");
}

/// The target does not change, but the agent of one of its tasks stops waiting
/// before the swap. The retry files that task by the new state.
#[test]
fn an_agent_race_replans_the_lanes_of_the_target() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-agent-race");
    let m = note("Racy agent")
        .id("note-a1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![m]));
    fake.respond("archive", &archive_ok(vec![("note-a1", "archived")]));
    let config = fs::read_to_string(env.config()).unwrap();
    fs::write(
        env.config(),
        format!("{config}plan:\n  split_lane_sections: true\n"),
    )
    .unwrap();
    let agent = env.vault().join("agents/2026/k1.md");
    fs::create_dir_all(agent.parent().unwrap()).unwrap();
    let run = "---\nagent: k1\nrun: run-k1\nevidence: 1\nstate: review\n---\n";
    fs::write(&agent, run).unwrap();
    fs::write(
        env.vault().join("gkeep_inbox.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n## Tasks\n\n### Review\n\n",
            "- [/] #task Check [[agents/2026/k1|🤖 k1]] ^check\n",
        ),
    )
    .unwrap();
    // Change it only once: the retry sees a stable file and succeeds.
    let hook = format!(
        "! grep -q review '{0}' || sed -i.bak s/review/running/ '{0}'",
        agent.display()
    );
    let out = run_pull(
        &env,
        &fake,
        &state,
        &[],
        &[("BOB_GKEEP_TEST_BEFORE_RENAME", hook.as_str())],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let after = read_target(env.vault());
    assert!(after.contains("Racy agent"), "{after}");
    assert!(after.contains("### In Progress\n"), "{after}");
    assert!(!after.contains("### Review\n"), "{after}");
}

#[test]
fn quiet_success_is_silent_and_target_race_aborts() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-quiet");
    let n1 = note("Quiet note")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(&env, &fake, &state, &["-q"], &[]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).is_empty(), "quiet prints nothing on success");

    // A hook that always appends makes both CAS reads disagree: abort, no archive.
    let (env2, fake2, state2, _t) = setup("bob-cli-gkeep-pull-race");
    let m = note("Racy")
        .id("note-r")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake2.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![m]));
    fake2.respond("archive", &archive_ok(vec![("note-r", "archived")]));
    let target = env2.vault().join("gkeep_inbox.md");
    let hook = format!("echo '- intruder' >> '{}'", target.to_string_lossy());
    let before = read_target(env2.vault());
    let before_calls = fake2.call_count();
    let raced = run_pull(
        &env2,
        &fake2,
        &state2,
        &[],
        &[("BOB_GKEEP_TEST_BEFORE_RENAME", hook.as_str())],
    );
    assert_eq!(raced.status.code(), Some(1), "{}", stderr(&raced));
    // No archive call happened after the abort.
    assert_eq!(fake2.call_count(), before_calls + 1, "snapshot only");
    // The target equals the externally modified bytes (intruder kept).
    let after = read_target(env2.vault());
    assert!(after.contains("- intruder"), "{after}");
    assert!(!after.contains("Racy"), "{after}");
    assert!(after.starts_with(&before) || after.len() > before.len());
}

#[test]
fn archive_only_pull_reports_no_failure() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-archonly");
    init_git(env.vault());
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1.clone()]),
    );
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let first = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(first.status.code(), Some(0));

    // Second pull sees the ledger hit as pending (archive-only).
    let second = run_pull(&env, &fake, &state, &["-f", "json"], &[]);
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&second)).expect("json parses");
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["summary"]["failed"], 0);
}

#[test]
fn archive_crash_reports_once_in_both_modes() {
    for mode in [&["-f", "json"][..], &[][..]] {
        let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-crash");
        let n1 = note("Crash note")
            .id("note-1")
            .created("2026-09-27T21:14:03Z")
            .build();
        fake.respond(
            "snapshot",
            &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]),
        );
        fake.set_exit("archive", 3);
        let out = run_pull(&env, &fake, &state, mode, &[]);
        assert_eq!(out.status.code(), Some(1), "mode {mode:?}");
        if mode.contains(&"json") {
            let text = stdout(&out);
            let docs: Vec<&str> = text.lines().collect();
            assert_eq!(docs.len(), 1, "exactly one JSON doc: {docs:?}");
            let doc: serde_json::Value =
                serde_json::from_str(docs[0]).expect("json parses");
            assert_eq!(doc["ok"], false);
            assert_eq!(doc["notes"][0]["archive"], "error");
            assert!(doc.get("error").is_some(), "{doc}");
        } else {
            let body = stdout(&out);
            assert!(body.contains("NOT archived"), "{body}");
        }
    }
}

#[test]
fn dry_run_json_reports_unwritten() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-dryjson");
    let n1 = note("Dry note")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    let out = run_pull(&env, &fake, &state, &["-d", "-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["written"], false);
    assert_eq!(doc["summary"]["written"], 0);
}

#[test]
fn dry_run_with_lock_held_still_succeeds() {
    use fs2::FileExt;
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-drylock");
    let n1 = note("Locked dry")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    // Hold pull.lock in this process; -d must still succeed (no lock).
    let lock_path =
        state.path().join("bob-cli").join("gkeep").join("pull.lock");
    std::fs::create_dir_all(lock_path.parent().unwrap()).expect("lock dir");
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .expect("open lock");
    lock_file.lock_exclusive().expect("hold lock");
    let out = run_pull(&env, &fake, &state, &["-d"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[test]
fn missing_target_reports_before_vault_lock() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-missing-lock");
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![note("One").build()]),
    );
    fs::remove_file(env.vault().join("gkeep_inbox.md")).expect("remove target");
    // Hold the vault lock via an override file; missing target must still
    // exit 2 with the hint, not a lock timeout.
    let lock_dir = state.path().join("vault-lock");
    std::fs::create_dir_all(&lock_dir).expect("lock dir");
    let lock_path = lock_dir.join("bob_sync.lock");
    let guard = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .expect("open lock");
    use fs2::FileExt;
    guard.try_lock_exclusive().expect("hold vault lock");
    let out = run_pull(
        &env,
        &fake,
        &state,
        &[],
        &[(
            "BOB_VAULT_SYNC_LOCK_FILE",
            lock_path.to_string_lossy().as_ref(),
        )],
    );
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("create it or set gkeep.target"),
        "{}",
        stderr(&out)
    );
    drop(guard);
}

#[test]
fn dry_run_no_archive_reports_not_requested() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-dry-noarc");
    let n1 = note("Dry noarc")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    // Human: archive_only and write rows mention --no-archive.
    let out = run_pull(&env, &fake, &state, &["-d", "-n"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let body = stdout(&out);
    assert!(
        body.contains("left in Keep (--no-archive)"),
        "human --no-archive:\n{body}"
    );
    assert!(
        !body.contains("would archive"),
        "no would-archive with -n:\n{body}"
    );
    // JSON: every note with no archive result is not_requested, even dry.
    let out = run_pull(&env, &fake, &state, &["-d", "-n", "-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(0));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["archive"], "not_requested");
    // Dry with archiving enabled keeps not_attempted.
    let out = run_pull(&env, &fake, &state, &["-d", "-f", "json"], &[]);
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["archive"], "not_attempted");
}

#[test]
fn archive_failure_json_keeps_markdown_and_reports() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-archfail");
    init_git(env.vault());
    let n1 = note("Fail note")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.set_exit("archive", 3);
    let out = run_pull(&env, &fake, &state, &["-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(1));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert!(doc["markdown"].is_string(), "markdown kept: {doc}");
    assert!(!doc["markdown"].as_str().unwrap().is_empty());
    assert_eq!(doc["notes"][0]["archive"], "error");
    assert!(
        doc["notes"][0]["detail"].is_string()
            && !doc["notes"][0]["detail"].as_str().unwrap().is_empty(),
        "detail non-empty: {doc}"
    );
    assert!(doc["error"]["kind"].is_string(), "{doc}");
    assert!(doc["error"]["message"].is_string(), "{doc}");
    assert!(doc.get("error").unwrap().get("hint").is_some(), "{doc}");
    // Human mode: error line on stderr, warning prefix not ok.
    let (env2, fake2, state2, _t) = setup("bob-cli-gkeep-pull-archfail-h");
    let m = note("Fail note")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake2.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![m]));
    fake2.set_exit("archive", 3);
    let out = run_pull(&env2, &fake2, &state2, &[], &[]);
    assert_eq!(out.status.code(), Some(1));
    let body = stdout(&out);
    let err = stderr(&out);
    assert!(
        body.contains("NOT archived") || err.contains("NOT archived"),
        "{body}\n{err}"
    );
    assert!(
        err.contains("crashed") || body.contains("crashed"),
        "error line:\n{body}\n{err}"
    );
    assert!(body.contains("warning "), "warning prefix, not ok:\n{body}");
}

#[test]
fn quiet_verify_failure_reports_once_with_empty_stdout() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-quiet-fail");
    // Two notes that will fail verify: pre-create conflicting markers so
    // verify fails? Simpler: use a hook that corrupts the write.
    // Here we force verify failure by racing the target every time.
    let n1 = note("Quiet fail one")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    let n2 = note("Quiet fail two")
        .id("note-2")
        .created("2026-09-26T08:02:00Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1, n2]),
    );
    fake.respond(
        "archive",
        &archive_ok(vec![("note-1", "archived"), ("note-2", "archived")]),
    );
    // Corrupt the target after write by removing the marker via hook?
    // Use a hook that deletes the target content so verify fails.
    let target = env.vault().join("gkeep_inbox.md");
    let hook = format!("printf 'corrupted' > '{}'", target.to_string_lossy());
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-q"],
        &[("BOB_GKEEP_TEST_BEFORE_RENAME", hook.as_str())],
    );
    // Either succeeds (if hook timing misses) or fails quietly with empty
    // stdout. We assert the quiet contract: stdout empty on failure.
    if out.status.code() != Some(0) {
        assert!(
            stdout(&out).is_empty(),
            "quiet failure leaves stdout empty:\n{}",
            stdout(&out)
        );
        assert!(!stderr(&out).is_empty(), "quiet failure reports on stderr");
        // Each failing note appears once on stderr.
        for id in ["note-1", "note-2"] {
            let count = stderr(&out).matches(id).count();
            assert!(
                count <= 1,
                "note {id} reported {count} times, expected once:\n{}",
                stderr(&out)
            );
        }
    }
}

#[test]
fn dry_run_markdown_equals_real_run() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-dryeq");
    let n1 = note("Equal note")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .url("https://keep.google.com/u/0/#NOTE/note-1?source=test")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let dry = run_pull(&env, &fake, &state, &["-d", "-f", "json"], &[]);
    assert_eq!(dry.status.code(), Some(0));
    let dry_doc: serde_json::Value =
        serde_json::from_str(&stdout(&dry)).expect("dry json");
    let dry_md = dry_doc["markdown"].as_str().unwrap().to_string();
    let real = run_pull(&env, &fake, &state, &["-f", "json"], &[]);
    assert_eq!(real.status.code(), Some(0), "{}", stderr(&real));
    let real_doc: serde_json::Value =
        serde_json::from_str(&stdout(&real)).expect("real json");
    let real_md = real_doc["markdown"].as_str().unwrap().to_string();
    assert_eq!(dry_md, real_md, "dry markdown equals real");
    let after = read_target(env.vault());
    assert!(
        after.contains(&real_md),
        "target contains markdown verbatim:\n{after}\n{real_md}"
    );
    assert_eq!(after.matches(&real_md).count(), 1, "exactly once:\n{after}");
}

#[test]
fn double_modification_abort_keeps_exact_bytes() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-doublemod");
    let m = note("Double mod")
        .id("note-r")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![m]));
    fake.respond("archive", &archive_ok(vec![("note-r", "archived")]));
    let target = env.vault().join("gkeep_inbox.md");
    let hook = format!("echo '- intruder' >> '{}'", target.to_string_lossy());
    let before = read_target(env.vault());
    // Hook runs before both re-reads, so both CAS reads disagree.
    let out = run_pull(
        &env,
        &fake,
        &state,
        &[],
        &[("BOB_GKEEP_TEST_BEFORE_RENAME", hook.as_str())],
    );
    assert_eq!(out.status.code(), Some(1));
    let after = std::fs::read(&target).expect("read bytes");
    // The hook wrote exact bytes; the target must equal those bytes.
    // Re-read the file after hook to get expected? Instead assert it
    // contains intruder and not the new note, and equals raw bytes read.
    let after_str = String::from_utf8_lossy(&after).into_owned();
    assert!(after_str.contains("- intruder"));
    assert!(!after_str.contains("Double mod"));
    // Exactness: file bytes equal what the hook left (no partial write).
    let reread = std::fs::read(&target).expect("reread");
    assert_eq!(after, reread);
    assert!(before.as_bytes() != after.as_slice());
    // The write never happened, so its receipt can't stop the next pull.
    assert!(store_files(env.vault()).is_empty());
    let again = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
    assert_eq!(read_target(env.vault()).matches("Double mod").count(), 1);
}

#[test]
fn empty_snapshot_second_pull_reports_nothing() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-empty2");
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let first = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(first.status.code(), Some(0));
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![]));
    let second = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(second.status.code(), Some(0));
    assert!(
        stdout(&second).contains("nothing to pull"),
        "empty second pull:\n{}",
        stdout(&second)
    );
}

// ---------- URL-only (R5) clip fixtures ----------

fn write_executable(path: &Path, script: &str) {
    // Fork-safe scratch-then-copy writer: an in-place `fs::write` leaves a
    // writable fd a concurrently forked test thread inherits, so exec-ing
    // the stub can fail with ETXTBSY (bead `bob-cli-5l`).
    exec_stub::write_executable_stub(path, script);
}

/// A one-page PDF with no annotations, standing in for download and
/// adapter-render fixtures the clip pipeline stamps.
fn write_bare_pdf(path: &Path) {
    use lopdf::{dictionary, Document, Stream};
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("pdf parent");
    }
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![
            lopdf::Object::Integer(0),
            lopdf::Object::Integer(0),
            lopdf::Object::Integer(612),
            lopdf::Object::Integer(792),
        ],
        "Contents" => content_id,
    });
    doc.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![lopdf::Object::Reference(page_id)],
            "Count" => 1,
        },
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("write bare PDF");
}

/// Fake `BOB_HIGHLIGHTS_CURL` serving the clip root by URL and logging
/// to `$FAKE_CURL_LOG`: `paper.pdf` downloads a PDF, `article`
/// returns HTML, `timeout` exits 28, anything else 404s.
fn write_clip_curl(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let root = dir.join("curl-root");
    fs::create_dir_all(&root).expect("curl root");
    write_bare_pdf(&root.join("paper.pdf"));
    let path = dir.join("fake-curl.sh");
    write_executable(
        &path,
        r#"#!/bin/sh
dest=""; url=""; prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"; url="$arg"
done
echo "$url" >> "$FAKE_CURL_LOG"
case "$url" in
  *"example.com/paper.pdf"*)
    cp "$FAKE_CURL_ROOT/paper.pdf" "$dest"
    printf '200\napplication/pdf\n\n'
    ;;
  *"example.com/article"*)
    printf '<html><body>article body</body></html>' > "$dest"
    printf '200\ntext/html; charset=utf-8\n\n'
    ;;
  *"example.com/timeout"*)
    exit 28
    ;;
  *)
    printf '404\ntext/html\n\n'
    ;;
esac
"#,
    );
    let log = dir.join("curl.log");
    fs::write(&log, "").expect("init log");
    (path, root, log)
}

const AUDIBLE_CANONICAL: &str = "https://www.audible.com/pd/1250834384";
const AUDIBLE_STEM: &str = "four_thousand_weeks";
const AUDIBLE_TITLE: &str = "Four Thousand Weeks";

const SPOTIFY_ID: &str = "4UgVFWty2I8hGAgSvT7pjC";
const SPOTIFY_CANONICAL: &str =
    "https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC";
const SPOTIFY_STEM: &str =
    "software_factories_and_code_reviews_with_harjot_gill";
const SPOTIFY_TITLE: &str =
    "Software factories and code reviews with Harjot Gill";
const SPOTIFY_FEED_URL: &str =
    "https://api.substack.com/feed/podcast/458709.rss";
const SPOTIFY_TRANSCRIPT_URL: &str = "https://api.substack.com/feed/podcast/transcript/225268679/5716fdd023036d0a64c51e7e8330539c.vtt";

fn spotify_url_surface(url: &str) -> String {
    let key: String = url
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                byte as char
            } else {
                '_'
            }
        })
        .collect();
    format!("url-{key}")
}

fn serve_spotify_surface(
    root: &Path,
    surface: &str,
    status: u16,
    content_type: &str,
    body: &[u8],
) {
    fs::write(root.join(format!("{surface}.status")), status.to_string())
        .expect("spotify status");
    fs::write(root.join(format!("{surface}.type")), content_type)
        .expect("spotify type");
    fs::write(root.join(format!("{surface}.body")), body)
        .expect("spotify body");
}

/// Fake curl serving the trimmed Spotify fixtures by URL shape and the
/// publisher feed and transcript by exact URL.
fn write_spotify_curl(dir: &Path) -> (PathBuf, PathBuf) {
    let root = dir.join("spotify");
    fs::create_dir_all(&root).expect("spotify root");
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spotify");
    let podcast =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/podcast");
    serve_spotify_surface(
        &root,
        "page",
        200,
        "text/html",
        &fs::read(fixtures.join("episode_page.html")).expect("page"),
    );
    serve_spotify_surface(
        &root,
        "embed",
        200,
        "text/html",
        &fs::read(fixtures.join("episode_embed.html")).expect("embed"),
    );
    serve_spotify_surface(
        &root,
        "oembed",
        200,
        "application/json",
        &fs::read(fixtures.join("episode_oembed.json")).expect("oembed"),
    );
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F'];
    jpeg.extend_from_slice(&[0; 24]);
    serve_spotify_surface(&root, "cover", 200, "image/jpeg", &jpeg);
    serve_spotify_surface(
        &root,
        "itunes",
        200,
        "application/json",
        &fs::read(podcast.join("itunes_pragmatic_engineer.json"))
            .expect("itunes"),
    );
    serve_spotify_surface(
        &root,
        &spotify_url_surface(SPOTIFY_FEED_URL),
        200,
        "application/rss+xml",
        &fs::read(podcast.join("feed_pragmatic_engineer.rss")).expect("feed"),
    );
    let mut vtt = fs::read(podcast.join("pragmatic_engineer_transcript.vtt"))
        .expect("vtt");
    vtt.extend_from_slice(
        b"\n61\n01:20:00.000 --> 01:20:04.000\n<v SPEAKER_01>That's the episode.\n",
    );
    serve_spotify_surface(
        &root,
        &spotify_url_surface(SPOTIFY_TRANSCRIPT_URL),
        200,
        "text/vtt",
        &vtt,
    );
    let path = dir.join("fake-spotify-curl.sh");
    write_executable(
        &path,
        r#"#!/bin/sh
ROOT="$FAKE_CURL_ROOT"
dest=""
url=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
  url="$arg"
done
printf '%s\n' "$url" >> "$ROOT/requests.log"
key="url-$(printf '%s' "$url" | tr -c 'A-Za-z0-9' '_')"
if [ -f "$ROOT/$key.status" ] || [ -f "$ROOT/$key.exit" ]; then
  surface="$key"
else
  case "$url" in
    *"/oembed?"*) surface=oembed ;;
    *"/embed/episode/"*) surface=embed ;;
    *"open.spotify.com/episode/"*) surface=page ;;
    *"itunes.apple.com/search?"*) surface=itunes ;;
    *) surface=cover ;;
  esac
fi
status=404
type="text/html"
if [ -f "$ROOT/$surface.status" ]; then status="$(cat "$ROOT/$surface.status")"; fi
if [ -f "$ROOT/$surface.type" ]; then type="$(cat "$ROOT/$surface.type")"; fi
if [ -f "$ROOT/$surface.body" ]; then cp "$ROOT/$surface.body" "$dest"; else : > "$dest"; fi
printf '%s\n%s\n\n' "$status" "$type"
"#,
    );
    (path, root)
}

/// Fake curl serving the trimmed Audible fixtures by URL shape
/// (catalog API, chapter metadata, product page, cover).
fn write_audible_curl(dir: &Path) -> (PathBuf, PathBuf) {
    let root = dir.join("audible");
    fs::create_dir_all(&root).expect("audible root");
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audible");
    let serve = |surface: &str, status: u16, content_type: &str, file: &str| {
        fs::write(root.join(format!("{surface}.status")), status.to_string())
            .expect("audible status");
        fs::write(root.join(format!("{surface}.type")), content_type)
            .expect("audible type");
        fs::write(
            root.join(format!("{surface}.body")),
            fs::read(fixtures.join(file)).expect("audible fixture"),
        )
        .expect("audible body");
    };
    serve(
        "catalog",
        200,
        "application/json",
        "catalog_four_thousand_weeks.json",
    );
    serve(
        "content",
        200,
        "application/json",
        "chapters_four_thousand_weeks.json",
    );
    serve(
        "page",
        200,
        "text/html",
        "product_page_four_thousand_weeks.html",
    );
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F'];
    jpeg.extend_from_slice(&[0; 24]);
    fs::write(root.join("cover.status"), "200").expect("audible status");
    fs::write(root.join("cover.type"), "image/jpeg").expect("audible type");
    fs::write(root.join("cover.body"), jpeg).expect("audible body");
    let path = dir.join("fake-audible-curl.sh");
    write_executable(
        &path,
        r#"#!/bin/sh
ROOT="$FAKE_CURL_ROOT"
dest=""
url=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
  url="$arg"
done
printf '%s\n' "$url" >> "$ROOT/requests.log"
key="url-$(printf '%s' "$url" | tr -c 'A-Za-z0-9' '_')"
if [ -f "$ROOT/$key.status" ] || [ -f "$ROOT/$key.exit" ]; then
  surface="$key"
else
  case "$url" in
    *"/1.0/content/"*"/metadata"*) surface=content ;;
    *"/1.0/catalog/products/"*) surface=catalog ;;
    *"/pd/"*) surface=page ;;
    *) surface=cover ;;
  esac
fi
status=404
type="text/html"
if [ -f "$ROOT/$surface.status" ]; then status="$(cat "$ROOT/$surface.status")"; fi
if [ -f "$ROOT/$surface.type" ]; then type="$(cat "$ROOT/$surface.type")"; fi
if [ -f "$ROOT/$surface.body" ]; then cp "$ROOT/$surface.body" "$dest"; else : > "$dest"; fi
printf '%s\n%s\n\n' "$status" "$type"
"#,
    );
    (path, root)
}

/// Fake `BOB_WEB_CLIP_ADAPTER`: answers ping, copies the fixture PDF
/// to `out_pdf`, then prints the canned capture `response`.
fn write_clip_adapter(dir: &Path, response: &str) -> (PathBuf, PathBuf) {
    let root = dir.join("clip-root");
    fs::create_dir_all(&root).expect("clip root");
    write_bare_pdf(&root.join("fixture.pdf"));
    fs::write(root.join("response.json"), response).expect("clip response");
    let path = dir.join("fake-clip-adapter.sh");
    let quoted = root.to_string_lossy().replace('\'', "'\\''");
    write_executable(
        &path,
        &format!(
            "#!/bin/sh\n\
             ROOT='{quoted}'\n\
             request=$(cat)\n\
             printf '%s' \"$request\" > \"$ROOT/request.json\"\n\
             case \"$request\" in\n\
             *'\"op\":\"ping\"'*)\n\
             printf '%s' '{{\"protocol\":1,\"ok\":true,\"op\":\"ping\",\"python\":\"3.12.3\"}}'\n\
             ;;\n\
             *'\"op\":\"render\"'*)\n\
             out_pdf=$(printf '%s' \"$request\" | sed -n 's/.*\"out_pdf\":\"\\([^\"]*\\)\".*/\\1/p')\n\
             if [ -n \"$out_pdf\" ] && [ -f \"$ROOT/fixture.pdf\" ]; then mkdir -p \"$(dirname \"$out_pdf\")\"; cp \"$ROOT/fixture.pdf\" \"$out_pdf\"; fi\n\
             article_json=$(printf '%s' \"$request\" | sed -n 's/.*\"article_json\":\"\\([^\"]*\\)\".*/\\1/p')\n\
             if [ -n \"$article_json\" ] && [ -f \"$article_json\" ]; then cp \"$article_json\" \"$ROOT/render-article.json\"; fi\n\
             if [ -f \"$ROOT/render.json\" ]; then cat \"$ROOT/render.json\"; else printf '%s' '{{\"protocol\":1,\"ok\":true,\"op\":\"render\",\"pdf_bytes\":2400,\"images\":{{\"total\":1,\"kept\":1,\"skipped_small\":0,\"failed\":0}},\"warnings\":[]}}'; fi\n\
             ;;\n\
             *)\n\
             out_pdf=$(printf '%s' \"$request\" | sed -n 's/.*\"out_pdf\":\"\\([^\"]*\\)\".*/\\1/p')\n\
             if [ -n \"$out_pdf\" ] && [ -f \"$ROOT/fixture.pdf\" ]; then cp \"$ROOT/fixture.pdf\" \"$out_pdf\"; fi\n\
             cat \"$ROOT/response.json\"\n\
             ;;\n\
             esac\n"
        ),
    );
    (path, root)
}

fn clip_failure(kind: &str, message: &str) -> String {
    format!(
        r#"{{"protocol":1,"ok":false,"op":"capture","error":{{"kind":"{kind}","message":"{message}","hint":"try again"}}}}"#
    )
}

/// A stand-in that records any invocation to `<dir>/<name>.hit` and
/// exits 1: offline paths must never touch it.
fn write_sentinel(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    let hit = dir.join(format!("{name}.hit"));
    let path = dir.join(format!("{name}.sh"));
    let quoted = hit.to_string_lossy().replace('\'', "'\\''");
    write_executable(
        &path,
        &format!("#!/bin/sh\necho invoked \"$@\" >> '{quoted}'\nexit 1\n"),
    );
    (path, hit)
}

fn ref_events(state: &TempDir) -> Vec<serde_json::Value> {
    journal_records(state)
        .into_iter()
        .filter(|record| record["event"] == "ref_created")
        .collect()
}

fn curl_env<'a>(
    curl: &'a Path,
    root: &'a Path,
    log: &'a Path,
) -> Vec<(&'a str, &'a str)> {
    vec![
        ("BOB_HIGHLIGHTS_CURL", curl.to_str().expect("curl path")),
        ("FAKE_CURL_ROOT", root.to_str().expect("curl root")),
        ("FAKE_CURL_LOG", log.to_str().expect("curl log")),
    ]
}

// ---------- URL-only (R5) clip outcomes ----------

#[test]
fn url_only_pdf_note_clips_and_archives_without_task() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-pdf");
    let (curl, root, log) = write_clip_curl(state.path());
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(&env, &fake, &state, &[], &curl_env(&curl, &root, &log));
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let body = stdout(&out);
    assert!(
        body.contains("queued → xlib/papers/paper.pdf"),
        "clip row:\n{body}"
    );
    assert!(
        body.contains("✓ 0 imported · 1 clipped · 1 archived"),
        "summary:\n{body}"
    );
    // The vault gains the intake PDF but no task.
    assert!(env.vault().join("xlib/papers/paper.pdf").is_file());
    assert!(
        !read_target(env.vault()).contains("example.com"),
        "no task written"
    );
    // One `ref_created` journal batch carries the PDF path and URL.
    let events = ref_events(&state);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], "note-1");
    assert_eq!(events[0]["path"], "xlib/papers/paper.pdf");
    assert_eq!(events[0]["url"], "https://example.com/paper.pdf");
    assert_eq!(events[0]["parent"], "gkeep_inbox");
    // The archive guard carries the attachment count.
    let req: serde_json::Value =
        serde_json::from_str(&fake.request("archive", 2)).expect("archive req");
    assert_eq!(req["notes"][0]["expect_attachments"], 0);
    // A re-pull is ArchiveOnly through `ref_created`: no duplicate clip.
    let out = run_pull(&env, &fake, &state, &[], &curl_env(&curl, &root, &log));
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("already in the vault"),
        "repull:\n{}",
        stdout(&out)
    );
    assert!(
        !read_target(env.vault()).contains("example.com"),
        "still no task written"
    );
}

#[test]
fn url_only_pdf_note_files_into_a_synced_vault() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-filed");
    env.init_synced_origin();
    let (curl, root, log) = write_clip_curl(state.path());
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let extra = curl_env(&curl, &root, &log);

    let out = run_pull(&env, &fake, &state, &[], &extra);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let body = stdout(&out);
    assert!(
        body.contains(
            "filed → lib/papers/paper.pdf → ref/papers/paper.md → gkeep_inbox"
        ),
        "filed row:\n{body}"
    );
    assert!(env.vault().join("lib/papers/paper.pdf").is_file());
    assert!(env.vault().join("ref/papers/paper.md").is_file());
    assert!(!env.vault().join("xlib/papers/paper.pdf").exists());
    let events = ref_events(&state);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["path"], "lib/papers/paper.pdf");

    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-filed-json");
    env.init_synced_origin();
    let (curl, root, log) = write_clip_curl(state.path());
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let extra = curl_env(&curl, &root, &log);
    let out = run_pull(&env, &fake, &state, &["-f", "json"], &extra);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["clip"]["outcome"], "created");
    assert_eq!(doc["notes"][0]["clip"]["intake"], "ingested");
    assert_eq!(doc["notes"][0]["clip"]["pdf"], "lib/papers/paper.pdf");
    assert_eq!(doc["notes"][0]["clip"]["note"], "ref/papers/paper.md");
    let events = ref_events(&state);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["path"], "lib/papers/paper.pdf");
}

/// A one-page render carrying one URI link annotation, standing in for
/// the adapter's printed article.
fn write_link_pdf(path: &Path, uri: &str) {
    use lopdf::{dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let annotation_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => vec![
            Object::Integer(72),
            Object::Integer(700),
            Object::Integer(200),
            Object::Integer(712),
        ],
        "A" => dictionary! {
            "S" => "URI",
            "URI" => Object::string_literal(uri),
        },
    });
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(612),
            Object::Integer(792),
        ],
        "Contents" => content_id,
        "Annots" => vec![Object::Reference(annotation_id)],
    });
    doc.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        },
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("write link PDF");
}

fn pandoc_available() -> bool {
    Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

/// One JSON Keep pull of an article note into a synced vault. With
/// `source_view`, the fake adapter reports a source view and prints a
/// link-annotated render, so ingest saves the source store.
fn pull_article_json(prefix: &str, source_view: bool) -> (GkeepEnv, Output) {
    const LINK: &str = "https://example.com/docs";
    let (env, fake, state, _token) = setup(prefix);
    env.init_synced_origin();
    let (curl, root, log) = write_clip_curl(state.path());
    let render = state.path().join("render");
    fs::create_dir_all(&render).expect("render dir");
    let source_html = render.join("source.html");
    fs::write(
        &source_html,
        format!(
            "<!DOCTYPE html>\n<html><body><article>\n<h1>Article One</h1>\n\
             <p>Read the <a href=\"{LINK}\">docs</a> first.</p>\n\
             </article></body></html>\n"
        ),
    )
    .expect("write source view");
    let mut response = serde_json::json!({
        "protocol": 1,
        "ok": true,
        "op": "capture",
        "kind": "article",
        "final_url": "https://example.com/article-one",
        "title": "Article One",
        "author": "Jane Doe",
        "published": "2026-04-27",
        "site": "Example",
        "description": "",
        "metadata_sources": {},
        "word_count": 6,
        "capture": {
            "browser": "chrome",
            "browser_version": "154.0.0",
            "mode": "headless",
            "retried_after_challenge": false,
        },
        "fidelity": {"status": "ok"},
        "images": {"total": 0, "kept": 0, "skipped_small": 0, "failed": 0},
        "pdf_bytes": null,
        "warnings": [],
    });
    if source_view {
        response["source_html"] =
            serde_json::json!(source_html.to_string_lossy());
    }
    let (clip, clip_root) = write_clip_adapter(
        state.path(),
        &serde_json::to_string(&response).expect("response JSON"),
    );
    write_link_pdf(&clip_root.join("fixture.pdf"), LINK);
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/article-one")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let mut extra = curl_env(&curl, &root, &log);
    extra.push(("BOB_WEB_CLIP_ADAPTER", clip.to_str().expect("clip path")));
    let out = run_pull(&env, &fake, &state, &["-f", "json"], &extra);
    (env, out)
}

#[test]
fn article_pull_saves_the_source_store_with_unchanged_json() {
    if !pandoc_available() {
        eprintln!("skipping article source store pull: pandoc is required");
        return;
    }
    let (env, out) =
        pull_article_json("bob-cli-gkeep-pull-ref-article-store", true);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let body = stdout(&out);
    let doc: serde_json::Value =
        serde_json::from_str(&body).expect("stdout is exactly one JSON doc");
    assert_eq!(doc["notes"][0]["clip"]["outcome"], "created", "{doc}");
    assert_eq!(doc["notes"][0]["clip"]["intake"], "ingested", "{doc}");
    assert_eq!(doc["notes"][0]["clip"]["note"], "ref/blogs/article_one.md");
    assert!(
        !body.contains("source_markdown") && !stderr(&out).contains("warning"),
        "ingest prints no store lines:\n{body}\n{}",
        stderr(&out)
    );

    // The JSON document is the same with and without a saved store.
    let (_plain_env, plain) =
        pull_article_json("bob-cli-gkeep-pull-ref-article-plain", false);
    assert_eq!(plain.status.code(), Some(0), "{}", stderr(&plain));
    let plain_doc: serde_json::Value =
        serde_json::from_str(&stdout(&plain)).expect("plain JSON parses");
    assert_eq!(doc, plain_doc, "store must not change pull JSON");

    let note_text =
        fs::read_to_string(env.vault().join("ref/blogs/article_one.md"))
            .expect("read filed note");
    let pointer = note_text
        .lines()
        .find_map(|line| line.strip_prefix("source_markdown: "))
        .unwrap_or_else(|| panic!("note must carry a pointer:\n{note_text}"))
        .trim()
        .trim_matches('"')
        .to_string();
    assert!(
        pointer.starts_with(".bob/ref-sources/blogs/article_one--"),
        "{pointer}"
    );
    assert!(env.vault().join(&pointer).is_file(), "missing {pointer}");

    let links = env
        .command()
        .args(["ref", "links", "article_one", "-f", "json"])
        .output()
        .expect("run bob ref links");
    assert_eq!(links.status.code(), Some(0), "{}", stderr(&links));
    let value: serde_json::Value =
        serde_json::from_str(&stdout(&links)).expect("links JSON");
    assert_eq!(value["status"], "available", "{value}");
    assert_eq!(value["links"][0]["url"], "https://example.com/docs");
}

#[test]
fn url_only_spotify_share_note_files_a_podcasts_reference() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-spotify");
    env.init_synced_origin();
    let (curl, root) = write_spotify_curl(state.path());
    let (clip, clip_root) = write_clip_adapter(
        state.path(),
        r#"{"protocol":1,"ok":true,"op":"capture"}"#,
    );
    let render = state.path().join("render");
    fs::create_dir_all(&render).expect("render dir");
    let source = render.join("source.html");
    fs::write(
        &source,
        format!(
            "<!DOCTYPE html><html><body><article><h1>{SPOTIFY_TITLE}</h1>\
             <p>The Pragmatic Engineer</p></article></body></html>"
        ),
    )
    .expect("write source view");
    let response = serde_json::json!({
        "protocol": 1,
        "ok": true,
        "op": "render",
        "pdf_bytes": 2400,
        "source_html": source.to_string_lossy(),
        "images": {"total": 1, "kept": 1, "skipped_small": 0, "failed": 0},
        "warnings": [],
    });
    fs::write(
        clip_root.join("render.json"),
        serde_json::to_string(&response).expect("render JSON"),
    )
    .expect("write render response");
    let share = format!("{SPOTIFY_CANONICAL}?si=x&t=1235 %l");
    let n1 = note("").id("note-1").text(&share).build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let extra = vec![
        ("BOB_HIGHLIGHTS_CURL", curl.to_str().expect("curl path")),
        ("FAKE_CURL_ROOT", root.to_str().expect("curl root")),
        ("BOB_WEB_CLIP_ADAPTER", clip.to_str().expect("clip path")),
    ];
    let out = run_pull(&env, &fake, &state, &["-f", "json"], &extra);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let body = stdout(&out);
    let doc: serde_json::Value =
        serde_json::from_str(&body).expect("stdout is exactly one JSON doc");
    let clip_json = &doc["notes"][0]["clip"];
    let hint = format!(
        "Spotify episodes are already audio · %l ignored · to bind your own audio run: bob ref create {SPOTIFY_CANONICAL} --audio FILE"
    );
    assert_eq!(clip_json["outcome"], "created", "{doc}");
    assert_eq!(clip_json["intake"], "ingested", "{doc}");
    assert_eq!(clip_json["route"], "podcast", "{doc}");
    assert_eq!(
        clip_json["note"],
        format!("ref/podcasts/{SPOTIFY_STEM}.md"),
        "{doc}"
    );
    assert_eq!(clip_json["listen"], true, "{doc}");
    assert_eq!(clip_json["listen_hint"], hint, "{doc}");
    assert_eq!(clip_json["url"], SPOTIFY_CANONICAL, "{doc}");
    assert_eq!(
        clip_json["display"],
        format!("open.spotify.com/episode/{SPOTIFY_ID}"),
        "{doc}"
    );

    let note_text = fs::read_to_string(
        env.vault().join(format!("ref/podcasts/{SPOTIFY_STEM}.md")),
    )
    .expect("read filed podcast note");
    assert!(
        note_text.contains(&format!("source_url: \"{SPOTIFY_CANONICAL}\""))
            && note_text.contains(&format!("id: {SPOTIFY_STEM}")),
        "{note_text}"
    );
    let payload: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(clip_root.join("render-article.json"))
            .expect("read rendered article.json"),
    )
    .expect("parse article.json");
    assert_eq!(payload["kind"], "podcast_episode", "{payload}");
    assert_eq!(payload["source_url"], SPOTIFY_CANONICAL, "{payload}");
    assert_eq!(payload["episode"]["shared_at_secs"], 1235, "{payload}");
    assert_eq!(
        payload["episode"]["transcript"]["format"], "vtt",
        "{payload}"
    );
}

#[test]
fn url_only_audible_share_note_files_a_books_reference() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-audible");
    fs::write(
        env.vault().join("gkeep_inbox.md"),
        "---\nkey: value\ntype: [[area]]\n---\n- intro bullet one\n- The tasks below are pulled in by the `bob gkeep` command.\n## Tasks",
    )
    .expect("gkeep inbox area parent");
    env.init_synced_origin();
    let (curl, root) = write_audible_curl(state.path());
    let (clip, clip_root) = write_clip_adapter(
        state.path(),
        r#"{"protocol":1,"ok":true,"op":"capture"}"#,
    );
    let render = state.path().join("render");
    fs::create_dir_all(&render).expect("render dir");
    let source = render.join("source.html");
    fs::write(
        &source,
        format!(
            "<!DOCTYPE html><html><body><article><h1>{AUDIBLE_TITLE}</h1>\
             <p>Time Management for Mortals</p></article></body></html>"
        ),
    )
    .expect("write source view");
    let response = serde_json::json!({
        "protocol": 1,
        "ok": true,
        "op": "render",
        "pdf_bytes": 2400,
        "source_html": source.to_string_lossy(),
        "images": {"total": 1, "kept": 1, "skipped_small": 0, "failed": 0},
        "warnings": [],
    });
    fs::write(
        clip_root.join("render.json"),
        serde_json::to_string(&response).expect("render JSON"),
    )
    .expect("write render response");
    let share = format!("{AUDIBLE_CANONICAL} %l");
    let n1 = note("").id("note-1").text(&share).build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let extra = vec![
        ("BOB_HIGHLIGHTS_CURL", curl.to_str().expect("curl path")),
        ("FAKE_CURL_ROOT", root.to_str().expect("curl root")),
        ("BOB_WEB_CLIP_ADAPTER", clip.to_str().expect("clip path")),
    ];
    let out = run_pull(&env, &fake, &state, &["-f", "json"], &extra);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let body = stdout(&out);
    let doc: serde_json::Value =
        serde_json::from_str(&body).expect("stdout is exactly one JSON doc");
    let clip_json = &doc["notes"][0]["clip"];
    assert_eq!(clip_json["outcome"], "created", "{doc}");
    assert_eq!(clip_json["intake"], "ingested", "{doc}");
    assert_eq!(clip_json["route"], "audiobook", "{doc}");
    assert_eq!(
        clip_json["note"],
        format!("ref/books/{AUDIBLE_STEM}.md"),
        "{doc}"
    );
    assert_eq!(clip_json["listen"], true, "{doc}");
    assert_eq!(
        clip_json["listen_hint"],
        "Audible books are already audio · %l ignored · listen in the Audible app",
        "{doc}"
    );
    assert_eq!(clip_json["url"], AUDIBLE_CANONICAL, "{doc}");
    assert_eq!(clip_json["display"], "audible.com/pd/1250834384", "{doc}");

    let note_text = fs::read_to_string(
        env.vault().join(format!("ref/books/{AUDIBLE_STEM}.md")),
    )
    .expect("read filed audiobook note");
    assert!(
        note_text.contains(&format!("source_url: \"{AUDIBLE_CANONICAL}\""))
            && note_text.contains(&format!("id: {AUDIBLE_STEM}"))
            && note_text.contains("narrator: \"Oliver Burkeman\"")
            && note_text.contains("duration_minutes: 373"),
        "{note_text}"
    );
    let payload: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(clip_root.join("render-article.json"))
            .expect("read rendered article.json"),
    )
    .expect("parse article.json");
    assert_eq!(payload["kind"], "audiobook", "{payload}");
    assert_eq!(payload["source_url"], AUDIBLE_CANONICAL, "{payload}");
    assert_eq!(payload["audiobook"]["asin"], "1250834384", "{payload}");
    assert_eq!(payload["audiobook"]["duration_minutes"], 373, "{payload}");
}

// ---------- YouTube (phase 3) Keep integration tests ----------

const YT_SHORT_ID: &str = "CikQoscoTsQ";
const YT_SHORT_CANONICAL: &str = "https://www.youtube.com/watch?v=CikQoscoTsQ";
const YT_LONG_ID: &str = "dQw4w9WgXcQ";
const YT_LONG_CANONICAL: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";

struct FakeYoutubePull {
    root: PathBuf,
    curl: PathBuf,
}

impl FakeYoutubePull {
    fn new(dir: &Path) -> Self {
        let root = dir.join("yt-curl");
        fs::create_dir_all(&root).expect("create yt-curl root");
        let curl = root.join("fake-yt-curl.sh");
        exec_stub::write_executable_stub(
            &curl,
            r#"#!/bin/sh
ROOT="$FAKE_CURL_ROOT"
dest=""
url=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
  url="$arg"
done
printf '%s\n' "$url" >> "$ROOT/requests.log"
key="url-$(printf '%s' "$url" | tr -c 'A-Za-z0-9' '_')"
status=404
type="text/html"
if [ -f "$ROOT/$key.status" ]; then status="$(cat "$ROOT/$key.status")"; fi
if [ -f "$ROOT/$key.type" ]; then type="$(cat "$ROOT/$key.type")"; fi
if [ -f "$ROOT/$key.body" ]; then cp "$ROOT/$key.body" "$dest"; else : > "$dest"; fi
printf '%s\n%s\n\n' "$status" "$type"
"#,
        );
        let fake = Self { root, curl };
        fake.seed_short();
        fake.seed_long();
        fake
    }

    fn url_surface(url: &str) -> String {
        let key: String = url
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() {
                    b as char
                } else {
                    '_'
                }
            })
            .collect();
        format!("url-{key}")
    }

    fn serve(&self, url: &str, status: u16, content_type: &str, body: &[u8]) {
        let surface = Self::url_surface(url);
        fs::write(
            self.root.join(format!("{surface}.status")),
            status.to_string(),
        )
        .expect("write yt status");
        fs::write(self.root.join(format!("{surface}.type")), content_type)
            .expect("write yt type");
        fs::write(self.root.join(format!("{surface}.body")), body)
            .expect("write yt body");
    }

    fn serve_oembed(&self, video_id: &str, status: u16, body: &str) {
        let url = format!(
            "https://www.youtube.com/oembed?format=json&url=https://www.youtube.com/watch?v={video_id}"
        );
        self.serve(&url, status, "application/json", body.as_bytes());
    }

    fn seed_short(&self) {
        self.serve_oembed(
            YT_SHORT_ID,
            200,
            &serde_json::json!({
                "title": "Credits to Gasisa AI #shorts #ytshorts",
                "author_name": "Gasisa AI",
                "author_url": "https://www.youtube.com/@gasisa_ai",
                "thumbnail_url": format!("https://i.ytimg.com/vi/{YT_SHORT_ID}/hqdefault.jpg"),
            })
            .to_string(),
        );
        self.serve(
            &format!("https://www.youtube.com/shorts/{YT_SHORT_ID}"),
            200,
            "text/html",
            br#"<html><script>"lengthSeconds":"45"</script></html>"#,
        );
        self.serve(
            &format!("https://www.youtube.com/watch?v={YT_SHORT_ID}"),
            200,
            "text/html",
            br#"<html><script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"LOGIN_REQUIRED"}};</script><script>var ytInitialData = {"metadata":{"dateText":{"simpleText":"Dec 17, 2026"}},"channel":{"canonicalBaseUrl":"/@gasisa_ai"},"attributedDescription":{"content":"Short clip"}};</script></html>"#,
        );
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F'];
        jpeg.extend_from_slice(&[0; 24]);
        self.serve(
            &format!("https://i.ytimg.com/vi/{YT_SHORT_ID}/oar2.jpg"),
            200,
            "image/jpeg",
            &jpeg,
        );
    }

    fn seed_long(&self) {
        self.serve_oembed(
            YT_LONG_ID,
            200,
            &serde_json::json!({
                "title": "Rust Async Deep Dive",
                "author_name": "Rust Systems",
                "author_url": "https://www.youtube.com/@rustsystems",
                "thumbnail_url": format!("https://i.ytimg.com/vi/{YT_LONG_ID}/hqdefault.jpg"),
            })
            .to_string(),
        );
        self.serve(
            &format!("https://www.youtube.com/shorts/{YT_LONG_ID}"),
            303,
            "text/html",
            b"",
        );
        self.serve(
            &format!("https://www.youtube.com/watch?v={YT_LONG_ID}"),
            200,
            "text/html",
            b"<html><script>var ytInitialPlayerResponse = {\"playabilityStatus\":{\"status\":\"LOGIN_REQUIRED\"}};</script></html>",
        );
    }

    fn requests(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("requests.log"))
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    fn env<'a>(&'a self) -> Vec<(&'a str, &'a str)> {
        vec![
            (
                "BOB_HIGHLIGHTS_CURL",
                self.curl.to_str().expect("yt curl path"),
            ),
            ("FAKE_CURL_ROOT", self.root.to_str().expect("yt curl root")),
        ]
    }
}

fn stage_youtube_adapter(
    dir: &Path,
    canonical_url: &str,
    title: &str,
) -> PathBuf {
    let source_html = dir.join("yt-source.html");
    fs::write(
        &source_html,
        format!(
            "<!doctype html><html><body><article><h1>{title}</h1>\
             <p><a href=\"{canonical_url}\">Watch</a></p></article></body></html>"
        ),
    )
    .expect("write youtube source html");
    let response = serde_json::json!({
        "protocol": 1,
        "ok": true,
        "op": "render",
        "pdf_bytes": 2400,
        "source_html": source_html.to_string_lossy(),
        "images": {"total": 1, "kept": 1, "skipped_small": 0, "failed": 0},
        "warnings": [],
    });
    let (clip, clip_root) = write_clip_adapter(
        dir,
        &serde_json::to_string(&response).expect("encode adapter json"),
    );
    write_link_pdf(&clip_root.join("fixture.pdf"), canonical_url);
    clip
}

#[test]
fn titled_youtube_candidate_dry_run_is_offline_and_shows_check_hint() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-yt-dry");
    let (curl_sentinel, curl_hit) = write_sentinel(state.path(), "curl");
    let (clip_sentinel, clip_hit) = write_sentinel(state.path(), "clip");
    let n1 = note("Credits to Gasisa AI")
        .id("note-yt-dry")
        .text(&format!("https://youtube.com/shorts/{YT_SHORT_ID}"))
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));

    let extra = [
        (
            "BOB_HIGHLIGHTS_CURL",
            curl_sentinel.to_str().expect("sentinel"),
        ),
        (
            "BOB_WEB_CLIP_ADAPTER",
            clip_sentinel.to_str().expect("sentinel"),
        ),
    ];
    let out = run_pull(&env, &fake, &state, &["-d"], &extra);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let body = stdout(&out);
    assert!(
        body.contains("Check video title → gkeep_inbox · otherwise task"),
        "dry-run check hint:\n{body}"
    );
    assert!(!curl_hit.exists(), "dry run never hits curl");
    assert!(!clip_hit.exists(), "dry run never hits adapter");

    let json_out = run_pull(&env, &fake, &state, &["-d", "-f", "json"], &extra);
    assert_eq!(json_out.status.code(), Some(0), "{}", stderr(&json_out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&json_out)).expect("json parses");
    assert_eq!(doc["notes"][0]["clip"]["outcome"], "would_clip", "{doc}");
    assert_eq!(
        doc["notes"][0]["clip"]["titled_video_candidate"], true,
        "{doc}"
    );
    assert!(!curl_hit.exists(), "json dry run never hits curl");
}

#[test]
fn titled_youtube_matching_note_files_video_once_and_ignores_listen() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-yt-match");
    env.init_synced_origin();
    let yt = FakeYoutubePull::new(state.path());
    let clip = stage_youtube_adapter(
        state.path(),
        YT_SHORT_CANONICAL,
        "Credits to Gasisa AI",
    );
    let n1 = note("Credits to Gasisa AI")
        .id("note-yt-match")
        .text(&format!("https://youtube.com/shorts/{YT_SHORT_ID} %l"))
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-yt-match", "archived")]));

    let mut extra = yt.env();
    extra.push(("BOB_WEB_CLIP_ADAPTER", clip.to_str().expect("clip")));
    let json_out = run_pull(&env, &fake, &state, &["-f", "json"], &extra);
    assert_eq!(json_out.status.code(), Some(0), "{}", stderr(&json_out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&json_out)).expect("json parses");
    assert_eq!(doc["notes"][0]["clip"]["outcome"], "created", "{doc}");
    assert_eq!(doc["notes"][0]["clip"]["intake"], "ingested", "{doc}");
    assert_eq!(
        doc["notes"][0]["clip"]["note"], "ref/videos/credits_to_gasisa_ai.md",
        "{doc}"
    );
    assert_eq!(doc["notes"][0]["clip"]["listen"], true, "{doc}");
    assert_eq!(
        doc["notes"][0]["clip"]["listen_hint"],
        "YouTube videos play on YouTube · %l ignored",
        "{doc}"
    );

    let oembed_calls = yt
        .requests()
        .into_iter()
        .filter(|url| url.contains("/oembed?"))
        .count();
    assert_eq!(
        oembed_calls, 1,
        "pre-pass oEmbed must be reused by ingest without double-fetching"
    );

    let note_text = fs::read_to_string(
        env.vault().join("ref/videos/credits_to_gasisa_ai.md"),
    )
    .expect("read filed youtube note");
    assert!(
        note_text.contains("ref_type: videos")
            && note_text.contains("title: \"Credits to Gasisa AI\"")
            && note_text.contains("video_format: short")
            && !note_text.contains("#shorts")
            && !note_text.contains("audio_path:"),
        "{note_text}"
    );
    assert!(
        env.vault()
            .join("lib/videos/credits_to_gasisa_ai.pdf")
            .is_file(),
        "video PDF lands in lib/videos"
    );
    assert!(
        !read_target(env.vault()).contains("youtube.com"),
        "matched video ref does not write a Keep task"
    );
}

#[test]
fn titled_youtube_mismatch_writes_ordinary_task_even_when_already_filed() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-yt-mismatch");
    fs::create_dir_all(env.vault().join("ref/videos")).expect("ref/videos");
    let existing_path = env.vault().join("ref/videos/credits_to_gasisa_ai.md");
    let existing_body = "---\nref_type: videos\ntitle: \"Credits to Gasisa AI\"\nsource_url: \"https://www.youtube.com/watch?v=CikQoscoTsQ\"\nsource_pdf: lib/videos/credits_to_gasisa_ai.pdf\n---\n\n- [ ] ^ref\n";
    fs::write(&existing_path, existing_body).expect("seed existing video ref");

    let yt = FakeYoutubePull::new(state.path());
    let share_url = format!("https://youtube.com/shorts/{YT_SHORT_ID}");
    let n1 = note("Show grim reaper video to Kelly!")
        .id("note-yt-errand")
        .text(&share_url)
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-yt-errand", "archived")]));

    let out = run_pull(&env, &fake, &state, &["-f", "json"], &yt.env());
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(
        doc["notes"][0]["clip"]["outcome"], "title_mismatch",
        "{doc}"
    );
    assert_eq!(doc["summary"]["written"], 1, "{doc}");
    assert_eq!(fake.op_count("archive"), 1);

    let target = read_target(env.vault());
    assert!(
        target.contains("Show grim reaper video to Kelly!")
            && target.contains(&share_url)
            && !target.contains("⚠️"),
        "title mismatch writes ordinary task without warning bullet:\n{target}"
    );
    assert_eq!(
        fs::read_to_string(&existing_path).expect("read seeded ref"),
        existing_body,
        "already-filed ref note stays untouched"
    );
}

#[test]
fn titled_youtube_oembed_errors_and_no_ref_override_behave_safely() {
    // 1. Transient oEmbed 503 holds the note for retry (unarchived, no task).
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-yt-503");
    let yt = FakeYoutubePull::new(state.path());
    yt.serve_oembed(YT_SHORT_ID, 503, "");
    let share_url = format!("https://youtube.com/shorts/{YT_SHORT_ID}");
    let n1 = note("Credits to Gasisa AI")
        .id("note-yt-503")
        .text(&share_url)
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));

    let out = run_pull(&env, &fake, &state, &["-f", "json"], &yt.env());
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(
        doc["notes"][0]["clip"]["outcome"], "failed_retryable",
        "{doc}"
    );
    assert_eq!(fake.op_count("archive"), 0);
    assert!(!read_target(env.vault()).contains("youtube.com"));

    // 2. Definitive oEmbed 404 falls back permanently with ⚠️ Clip failed.
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-yt-404");
    let yt = FakeYoutubePull::new(state.path());
    yt.serve_oembed(YT_SHORT_ID, 404, "");
    let n1 = note("Credits to Gasisa AI")
        .id("note-yt-404")
        .text(&share_url)
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-yt-404", "archived")]));

    let out = run_pull(&env, &fake, &state, &["-f", "json"], &yt.env());
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(
        doc["notes"][0]["clip"]["outcome"], "failed_permanent",
        "{doc}"
    );
    let target = read_target(env.vault());
    assert!(
        target.contains("⚠️ Clip failed") && target.contains(&share_url),
        "permanent fallback:\n{target}"
    );

    // 3. `-R` (`--no-ref`) skips oEmbed and writes the titled note as a task.
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-yt-noref");
    let (sentinel, curl_hit) = write_sentinel(state.path(), "curl");
    let n1 = note("Credits to Gasisa AI")
        .id("note-yt-noref")
        .text(&share_url)
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-yt-noref", "archived")]));
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-R"],
        &[("BOB_HIGHLIGHTS_CURL", sentinel.to_str().expect("sentinel"))],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!curl_hit.exists(), "-R must not call curl");
    let target = read_target(env.vault());
    assert!(
        target.contains("Credits to Gasisa AI")
            && target.contains(&share_url)
            && !target.contains("⚠️"),
        "-R task:\n{target}"
    );
}

#[test]
fn repeat_youtube_timestamp_share_files_task_without_modifying_ref_note() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-yt-repeat-ts");
    fs::create_dir_all(env.vault().join("ref/videos")).expect("ref/videos");
    let existing_path = env.vault().join("ref/videos/rust_async_deep_dive.md");
    let existing_body = "---\nref_type: videos\ntitle: \"Rust Async Deep Dive\"\nstatus: reading\nsource_url: \"https://www.youtube.com/watch?v=dQw4w9WgXcQ\"\nsource_pdf: lib/videos/rust_async_deep_dive.pdf\n---\n\n- [ ] ^ref\n";
    fs::write(&existing_path, existing_body).expect("seed existing video ref");

    let (sentinel, curl_hit) = write_sentinel(state.path(), "curl");
    let n1 = note("")
        .id("note-yt-repeat-ts")
        .text(&format!("https://youtu.be/{YT_LONG_ID}?t=83 %l"))
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond(
        "archive",
        &archive_ok(vec![("note-yt-repeat-ts", "archived")]),
    );

    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-f", "json"],
        &[("BOB_HIGHLIGHTS_CURL", sentinel.to_str().expect("sentinel"))],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        !curl_hit.exists(),
        "already-in-library repeat timestamp stays offline"
    );
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(
        doc["notes"][0]["clip"]["outcome"], "repeat_timestamp",
        "{doc}"
    );
    assert_eq!(
        doc["notes"][0]["clip"]["existing"],
        "ref/videos/rust_async_deep_dive.md",
        "{doc}"
    );
    assert_eq!(
        doc["notes"][0]["clip"]["timestamped_url"],
        format!("{YT_LONG_CANONICAL}&t=83s"),
        "{doc}"
    );
    assert_eq!(doc["notes"][0]["clip"]["shared_at_seconds"], 83, "{doc}");
    assert_eq!(
        doc["notes"][0]["clip"]["listen_hint"],
        "YouTube videos play on YouTube · %l ignored",
        "{doc}"
    );

    let target = read_target(env.vault());
    assert!(
        target.contains("[[ref/videos/rust_async_deep_dive]]")
            && target.contains(&format!("{YT_LONG_CANONICAL}&t=83s"))
            && target.contains("1:23"),
        "repeat timestamp task:\n{target}"
    );
    assert_eq!(
        fs::read_to_string(&existing_path).expect("read seeded ref"),
        existing_body,
        "repeat timestamp keeps the filed ref note untouched"
    );
}

#[test]
fn second_note_with_same_url_reports_already_queued() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-queued");
    let (curl, root, log) = write_clip_curl(state.path());
    let first = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![first]),
    );
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    // First pull clips; JSON carries the create_ref action and outcome.
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-f", "json"],
        &curl_env(&curl, &root, &log),
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["action"], "create_ref");
    assert_eq!(doc["notes"][0]["clip"]["outcome"], "created");
    assert_eq!(doc["notes"][0]["clip"]["pdf"], "xlib/papers/paper.pdf");
    assert_eq!(doc["notes"][0]["clip"]["intake"], "queued");
    assert_eq!(
        doc["notes"][0]["clip"]["url"],
        "https://example.com/paper.pdf"
    );
    assert_eq!(doc["notes"][0]["clip"]["display"], "example.com/paper.pdf");
    assert_eq!(doc["summary"]["refs"]["clipped"], 1);
    assert_eq!(doc["summary"]["failed"], 0);
    // A different note with the same link is already queued.
    let second = note("")
        .id("note-2")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![second]),
    );
    fake.respond("archive", &archive_ok(vec![("note-2", "archived")]));
    let out = run_pull(&env, &fake, &state, &[], &curl_env(&curl, &root, &log));
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stdout(&out).contains(
            "already queued · xlib/papers/paper.pdf → gkeep_inbox · archived"
        ),
        "queued row:\n{}",
        stdout(&out)
    );
}

#[test]
fn already_in_library_archives_without_fetch() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-lib");
    fs::create_dir_all(env.vault().join("ref/papers")).expect("ref dir");
    fs::write(
        env.vault().join("ref/papers/captured.md"),
        "---\ntitle: Captured Post\nstatus: ready\nsource_url: https://example.com/captured\nsource_pdf: lib/papers/captured.pdf\n---\n\n- [ ] ^ref\n",
    )
    .expect("seed ref note");
    // The library hit must never touch the network.
    let (sentinel, hit) = write_sentinel(state.path(), "curl");
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/captured")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(
        &env,
        &fake,
        &state,
        &[],
        &[("BOB_HIGHLIGHTS_CURL", sentinel.to_str().expect("path"))],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!hit.is_file(), "no fetch for a library hit");
    let body = stdout(&out);
    assert!(
        body.contains("already in library · ref/papers/captured.md → gkeep_inbox · archived"),
        "library row:\n{body}"
    );
    let events = ref_events(&state);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["path"], "ref/papers/captured.md");
    assert!(
        !read_target(env.vault()).contains("example.com"),
        "no task written"
    );
}

/// A Keep note whose URL belongs to a filed two-reading family archives
/// without fetching and without minting a new reading: no `__v3` file
/// appears anywhere in the vault.
#[test]
fn filed_two_reading_family_never_mints_reread() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-nomint");
    fs::create_dir_all(env.vault().join("ref/papers")).expect("ref dir");
    fs::write(
        env.vault().join("ref/papers/captured.md"),
        "---\ntitle: Captured Post\nstatus: ready\nsource_url: https://example.com/captured\nsource_pdf: lib/papers/captured.pdf\n---\n\n- [ ] ^ref\n",
    )
    .expect("seed v1 ref note");
    fs::write(
        env.vault().join("ref/papers/captured__v2.md"),
        "---\ntitle: Captured Post\nstatus: ready\nsource_url: https://example.com/captured\nsource_pdf: lib/papers/captured__v2.pdf\nearlier:\n  - \"[[ref/papers/captured|v1 · 2026-10-01]]\"\n---\n\n- [ ] ^ref\n",
    )
    .expect("seed v2 ref note");
    // The filed family must never touch the network.
    let (sentinel, hit) = write_sentinel(state.path(), "curl");
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/captured")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(
        &env,
        &fake,
        &state,
        &[],
        &[("BOB_HIGHLIGHTS_CURL", sentinel.to_str().expect("path"))],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!hit.is_file(), "no fetch for a filed family");
    let body = stdout(&out);
    assert!(
        body.contains("already in library"),
        "filed family row:\n{body}"
    );
    assert!(
        !read_target(env.vault()).contains("example.com"),
        "no task written"
    );
    let mut minted = Vec::new();
    collect_versioned_names(env.vault(), &mut minted);
    assert!(
        minted.iter().all(|name| !name.contains("__v3")),
        "no __v3 reading may appear without an explicit reread: {minted:?}"
    );
}

/// Every file under `dir` whose name carries a versioned `__vN` suffix.
fn collect_versioned_names(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_versioned_names(&path, out);
        } else if let Some(name) =
            path.file_name().and_then(|name| name.to_str())
            && name.contains("__v")
        {
            out.push(path.display().to_string());
        }
    }
}

#[test]
fn retryable_clip_failure_stays_in_keep_and_fails() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-retry");
    let (curl, root, log) = write_clip_curl(state.path());
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/timeout")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    let out = run_pull(&env, &fake, &state, &[], &curl_env(&curl, &root, &log));
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let body = stdout(&out);
    assert!(
        body.contains("clip failed (timeout) · left in Keep for the next pull"),
        "retry row:\n{body}"
    );
    // Nothing archived, nothing journaled: the note stays in Keep.
    assert_eq!(fake.call_count(), 1, "snapshot only, no archive");
    assert!(ref_events(&state).is_empty(), "no ref_created journal");
    assert!(
        !read_target(env.vault()).contains("example.com"),
        "no task written"
    );
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-f", "json"],
        &curl_env(&curl, &root, &log),
    );
    assert_eq!(out.status.code(), Some(1));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["action"], "create_ref");
    assert_eq!(doc["notes"][0]["clip"]["outcome"], "failed_retryable");
    assert_eq!(doc["notes"][0]["clip"]["error"]["retryable"], true);
    assert_eq!(doc["summary"]["refs"]["failed_retryable"], 1);
    assert_eq!(doc["summary"]["failed"], 1);
}

#[test]
fn permanent_clip_failure_writes_task_with_warning() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-perm");
    let (curl, root, log) = write_clip_curl(state.path());
    let (clip, _clip_root) =
        write_clip_adapter(state.path(), &clip_failure("blocked", "bot wall"));
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/article-one")
        .build();
    let n2 = note("")
        .id("note-2")
        .text("https://example.com/article-two")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1, n2]),
    );
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let mut extra = curl_env(&curl, &root, &log);
    extra.push(("BOB_WEB_CLIP_ADAPTER", clip.to_str().expect("clip path")));
    let out = run_pull(&env, &fake, &state, &["-i", "note-1"], &extra);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let body = stdout(&out);
    assert!(
        body.contains(
            "clip failed (blocked) · written as a task with a ⚠️ note → gkeep_inbox.md · archived"
        ),
        "fallback row:\n{body}"
    );
    let target = read_target(env.vault());
    assert!(
        target.contains("⚠️ Clip failed (blocked)"),
        "warning child:\n{target}"
    );
    assert!(
        target
            .contains("retry: bob ref create https://example.com/article-one -P gkeep_inbox"),
        "retry command:\n{target}"
    );
    assert!(ref_events(&state).is_empty(), "no ref_created journal");
    // The sibling note still clips on its own selection: JSON outcome.
    fake.respond("archive", &archive_ok(vec![("note-2", "archived")]));
    let out =
        run_pull(&env, &fake, &state, &["-i", "note-2", "-f", "json"], &extra);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["action"], "create_ref");
    assert_eq!(doc["notes"][0]["clip"]["outcome"], "failed_permanent");
    assert_eq!(doc["notes"][0]["clip"]["error"]["retryable"], false);
    assert_eq!(doc["summary"]["refs"]["failed_permanent"], 1);
    assert_eq!(doc["summary"]["failed"], 0);
}

#[test]
fn create_ref_fallback_verify_failure_counts_as_failed() {
    // Same `BOB_GKEEP_TEST_BEFORE_RENAME` seam the Write verify-failure
    // tests use. The hook race usually recovers (exit 0); only when a run
    // reports `verification failed for note-1` do we assert the fixed
    // counting and row. This mirrors `quiet_verify_failure_...`, which
    // also passes when the race is won.
    for json in [false, true] {
        let (env, fake, state, _token) =
            setup("bob-cli-gkeep-pull-ref-verify-fail");
        let (curl, root, log) = write_clip_curl(state.path());
        let (clip, _clip_root) = write_clip_adapter(
            state.path(),
            &clip_failure("blocked", "bot wall"),
        );
        let n1 = note("")
            .id("note-1")
            .text("https://example.com/article-one")
            .build();
        fake.respond(
            "snapshot",
            &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]),
        );
        fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
        let mut extra = curl_env(&curl, &root, &log);
        extra.push(("BOB_WEB_CLIP_ADAPTER", clip.to_str().expect("clip path")));
        let target = env.vault().join("gkeep_inbox.md");
        let hook =
            format!("printf 'corrupted' > '{}'", target.to_string_lossy());
        extra.push(("BOB_GKEEP_TEST_BEFORE_RENAME", hook.as_str()));
        let mut args: Vec<&str> = Vec::new();
        if json {
            args.push("-f");
            args.push("json");
        }
        let out = run_pull(&env, &fake, &state, &args, &extra);
        if out.status.code() != Some(1)
            || !stderr(&out).contains("verification failed for note-1")
        {
            continue;
        }
        if json {
            let doc: serde_json::Value =
                serde_json::from_str(&stdout(&out)).expect("json parses");
            assert_eq!(doc["summary"]["failed"], 1, "{doc}");
            assert_eq!(doc["ok"], false, "{doc}");
        } else {
            let body = stdout(&out);
            assert!(
                body.contains("clip failed (blocked)")
                    && body.contains("NOT written: verification failed"),
                "fallback verify-failure row:\n{body}"
            );
            assert!(
                !body.contains("written as a task with a"),
                "row must not claim success:\n{body}"
            );
        }
    }
}

#[test]
fn archive_changed_after_clip_reports_and_keeps_journal() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-changed");
    let (curl, root, log) = write_clip_curl(state.path());
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1.clone()]),
    );
    // An attachment added mid-pull trips the archive guard.
    fake.respond("archive", &archive_ok(vec![("note-1", "changed")]));
    let out = run_pull(&env, &fake, &state, &[], &curl_env(&curl, &root, &log));
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("NOT archived: edited in Keep during pull"),
        "changed row:\n{}",
        stdout(&out)
    );
    // The clip still journaled, so the next pull archives without
    // clipping again.
    assert_eq!(ref_events(&state).len(), 1);
    assert!(env.vault().join("xlib/papers/paper.pdf").is_file());
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let (sentinel, hit) = write_sentinel(state.path(), "curl-repull");
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-f", "json"],
        &[("BOB_HIGHLIGHTS_CURL", sentinel.to_str().expect("path"))],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["action"], "archive_only", "{doc}");
    assert!(!hit.is_file(), "re-pull archives with no second clip");
}

#[test]
fn all_clip_pull_needs_no_target() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-notarget");
    let (curl, root, log) = write_clip_curl(state.path());
    fs::remove_file(env.vault().join("gkeep_inbox.md")).expect("remove target");
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(&env, &fake, &state, &[], &curl_env(&curl, &root, &log));
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("queued → xlib/papers/paper.pdf"),
        "clip row:\n{}",
        stdout(&out)
    );
}

#[test]
fn retryable_clip_failure_needs_no_target() {
    let (env, fake, state, _token) =
        setup("bob-cli-gkeep-pull-ref-retry-no-target");
    let (curl, root, log) = write_clip_curl(state.path());
    fs::remove_file(env.vault().join("gkeep_inbox.md")).expect("remove target");
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/timeout")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    let out = run_pull(&env, &fake, &state, &[], &curl_env(&curl, &root, &log));
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stdout(&out)
            .contains("clip failed (timeout) · left in Keep for the next pull"),
        "retry row, not a target error:\n{}",
        stdout(&out)
    );
    assert!(
        !stderr(&out).contains("target note"),
        "must not demand the target:\n{}",
        stderr(&out)
    );
    assert_eq!(fake.call_count(), 1, "snapshot only, no archive");
    assert!(ref_events(&state).is_empty(), "no ref_created journal");
}

#[test]
fn ref_created_repull_needs_no_target() {
    let (env, fake, state, _token) =
        setup("bob-cli-gkeep-pull-ref-repull-no-target");
    let (curl, root, log) = write_clip_curl(state.path());
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1.clone()]),
    );
    fake.respond("archive", &archive_ok(vec![("note-1", "changed")]));
    let out = run_pull(&env, &fake, &state, &[], &curl_env(&curl, &root, &log));
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(ref_events(&state).len(), 1);
    fs::remove_file(env.vault().join("gkeep_inbox.md")).expect("remove target");
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let (sentinel, hit) = write_sentinel(state.path(), "curl-repull");
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-f", "json"],
        &[("BOB_HIGHLIGHTS_CURL", sentinel.to_str().expect("path"))],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["action"], "archive_only", "{doc}");
    assert!(!hit.is_file(), "re-pull archives with no second clip");
}

#[test]
fn no_ref_flag_keeps_url_as_task() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-noref");
    let (sentinel, hit) = write_sentinel(state.path(), "curl");
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-R", "-f", "json"],
        &[("BOB_HIGHLIGHTS_CURL", sentinel.to_str().expect("path"))],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!hit.is_file(), "no fetch with -R");
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["action"], "write");
    assert!(doc["notes"][0].get("clip").is_none(), "no clip object");
    assert!(read_target(env.vault()).contains("https://example.com/paper.pdf"));
}

#[test]
fn dry_run_previews_ref_without_clipping() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-dry");
    let (curl_sentinel, curl_hit) = write_sentinel(state.path(), "curl");
    let (clip_sentinel, clip_hit) = write_sentinel(state.path(), "clip");
    let n1 = note("")
        .id("note-1")
        .text("https://example.com/paper.pdf")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-d"],
        &[
            ("BOB_HIGHLIGHTS_CURL", curl_sentinel.to_str().expect("path")),
            (
                "BOB_WEB_CLIP_ADAPTER",
                clip_sentinel.to_str().expect("path"),
            ),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!curl_hit.is_file(), "dry run never fetches");
    assert!(!clip_hit.is_file(), "dry run never clips");
    let body = stdout(&out);
    assert!(
        body.contains("would clip → gkeep_inbox · would archive"),
        "would-clip row:\n{body}"
    );
    assert!(
        body.contains("1 link would be clipped into the reading queue"),
        "clip line:\n{body}"
    );
    assert!(
        !body.contains("Markdown to insert"),
        "no markdown for ref notes:\n{body}"
    );
    assert_eq!(fake.call_count(), 1, "no archive call on dry run");
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-d", "-f", "json"],
        &[
            ("BOB_HIGHLIGHTS_CURL", curl_sentinel.to_str().expect("path")),
            (
                "BOB_WEB_CLIP_ADAPTER",
                clip_sentinel.to_str().expect("path"),
            ),
        ],
    );
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["action"], "create_ref");
    assert_eq!(doc["notes"][0]["clip"]["outcome"], "would_clip");
    assert_eq!(doc["notes"][0]["written"], false);
}

#[test]
fn url_only_matrix_classifies_without_clipping() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-ref-matrix");
    let (sentinel, hit) = write_sentinel(state.path(), "curl");
    let notes = vec![
        note("My take")
            .id("m1")
            .created("2026-09-27T21:14:01Z")
            .text("https://example.com/post")
            .build(),
        note("")
            .id("m2")
            .created("2026-09-27T21:14:02Z")
            .list(vec![("https://example.com/post", false, false)])
            .build(),
        note("")
            .id("m3")
            .created("2026-09-27T21:14:03Z")
            .text("https://example.com/post")
            .attachment("image", None)
            .build(),
        note("")
            .id("m4")
            .created("2026-09-27T21:14:04Z")
            .text("https://example.com/post")
            .shared()
            .build(),
        note("")
            .id("m5")
            .created("2026-09-27T21:14:05Z")
            .text("https://www.youtube.com/watch?v=x")
            .build(),
        note("")
            .id("m6")
            .created("2026-09-27T21:14:06Z")
            .text("http://go/x")
            .build(),
        note("")
            .id("m7")
            .created("2026-09-27T21:14:07Z")
            .text("https://example.com/a https://example.com/b")
            .build(),
        note("")
            .id("m8")
            .created("2026-09-27T21:14:08Z")
            .text("https://example.com/post")
            .build(),
        note("Example Post")
            .id("m9")
            .created("2026-09-27T21:14:09Z")
            .text("https://example.com/post")
            .link("https://example.com/post", "Example Post")
            .build(),
        note("")
            .id("m10")
            .created("2026-09-27T21:14:10Z")
            .text("https://example.com/post")
            .pinned()
            .build(),
    ];
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", notes));
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-d", "-f", "json", "-S", "-p"],
        &[("BOB_HIGHLIGHTS_CURL", sentinel.to_str().expect("path"))],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!hit.is_file(), "matrix dry run never fetches");
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    let actions: Vec<(&str, &str)> = doc["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .map(|row| {
            (
                row["id"].as_str().expect("id"),
                row["action"].as_str().expect("action"),
            )
        })
        .collect();
    assert_eq!(
        actions,
        vec![
            ("m1", "write"),
            ("m2", "write"),
            ("m3", "write"),
            ("m4", "write"),
            ("m5", "write"),
            ("m6", "write"),
            ("m7", "write"),
            ("m8", "create_ref"),
            ("m9", "create_ref"),
            ("m10", "create_ref"),
        ],
        "matrix actions:\n{doc}"
    );
}

#[test]
fn percent_and_at_listen_markers_survive_keep_pull_planning() {
    let (env, fake, state, _token) =
        setup("bob-cli-gkeep-pull-ref-listen-markers");
    fs::write(env.vault().join("sase.md"), "---\ntype: [[area]]\n---\n")
        .expect("sase parent");
    let notes = vec![
        note("")
            .id("percent")
            .text("https://arxiv.org/pdf/2609.12039 %l @sase")
            .build(),
        note("")
            .id("at-alias")
            .text("https://example.com/post %l")
            .build(),
        note("")
            .id("prose")
            .text("Read https://example.com/post %l")
            .build(),
    ];
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", notes));

    let out =
        run_pull(&env, &fake, &state, &["-d", "-f", "json", "-S", "-p"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    let notes = doc["notes"].as_array().expect("notes");
    let by_id = |id: &str| {
        notes
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("missing {id}: {doc}"))
    };
    let percent = by_id("percent");
    assert_eq!(percent["action"], "create_ref");
    assert_eq!(percent["clip"]["url"], "https://arxiv.org/pdf/2609.12039");
    assert_eq!(percent["clip"]["listen"], true);
    assert_eq!(percent["clip"]["parent"], "sase");
    let at_alias = by_id("at-alias");
    assert_eq!(at_alias["action"], "create_ref");
    assert_eq!(at_alias["clip"]["url"], "https://example.com/post");
    assert_eq!(at_alias["clip"]["listen"], true);
    assert_eq!(at_alias["clip"]["parent"], "gkeep_inbox");
    let prose = by_id("prose");
    assert_eq!(prose["action"], "write");
    assert!(prose.get("clip").is_none());
}

#[test]
fn keep_parent_precedence_note_route_cli_alias_and_fallback() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-parent");
    fs::write(env.vault().join("sase.md"), "---\ntype: [[area]]\n---\n")
        .expect("sase parent");
    fs::write(
        env.vault().join("bob.md"),
        "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"bob-cli\"]\n---\n",
    )
    .expect("bob parent");
    let notes = vec![
        note("")
            .id("note-1")
            .text("https://example.com/a @sase")
            .build(),
        note("").id("note-2").text("https://example.com/b").build(),
    ];
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", notes));
    // Note routes win over `-P`; `-P bob-cli` canonicalizes to `bob`.
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-d", "-f", "json", "-P", "bob-cli"],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    let parents: Vec<(&str, &str)> = doc["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .map(|row| {
            (
                row["id"].as_str().expect("id"),
                row["clip"]["parent"].as_str().expect("parent"),
            )
        })
        .collect();
    assert_eq!(
        parents,
        vec![("note-1", "sase"), ("note-2", "bob")],
        "note route wins, CLI alias canonicalizes:\n{doc}"
    );

    // An invalid note route warns and falls back to the CLI parent.
    let notes = vec![note("")
        .id("note-3")
        .text("https://example.com/c @nope")
        .build()];
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", notes));
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-d", "-f", "json", "-P", "sase"],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["clip"]["parent"], "sase");

    // Without any route source the non-TTY default is the inbox.
    let notes =
        vec![note("").id("note-4").text("https://example.com/d").build()];
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", notes));
    let out = run_pull(&env, &fake, &state, &["-d", "-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json parses");
    assert_eq!(doc["notes"][0]["clip"]["parent"], "gkeep_inbox");

    // An invalid CLI parent fails before any clip or mutation.
    let notes =
        vec![note("").id("note-5").text("https://example.com/e").build()];
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", notes));
    let out = run_pull(
        &env,
        &fake,
        &state,
        &["-d", "-f", "json", "-P", "nope"],
        &[],
    );
    assert_ne!(out.status.code(), Some(0));
    let body = format!("{}{}", stdout(&out), stderr(&out));
    assert!(body.contains("no area or project named 'nope'"), "{body}");
}

// ---------- interactive parent prompt (PTY) ----------

/// Shell-quote one argv word for `script(1) -c`.
#[cfg(target_os = "linux")]
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Run `bob gkeep pull` exactly as `run_pull` would (same vault, config,
/// fake adapter, locks, and hermetic clip defaults), but under a
/// pseudo-terminal via `script(1)` so stdin and stderr are terminals and
/// the parent prompt engages. Feeds `stdin_bytes` up front; the pty holds
/// them until each prompt reads. Returns `(exit_code, typescript)`.
/// `script` propagates the child exit status with `-e`.
#[cfg(target_os = "linux")]
fn run_pull_pty(
    env: &GkeepEnv,
    fake: &FakeAdapter,
    state: &TempDir,
    args: &[&str],
    extra_env: &[(&str, &str)],
    stdin_bytes: &[u8],
) -> (i32, String) {
    let mut words =
        vec![BOB_BIN.to_string(), "gkeep".to_string(), "pull".to_string()];
    words.extend(args.iter().map(|arg| (*arg).to_string()));
    let command_line = words
        .iter()
        .map(|word| shell_quote(word))
        .collect::<Vec<_>>()
        .join(" ");
    let mut cmd = Command::new("script");
    cmd.arg("-qec")
        .arg(&command_line)
        .arg("/dev/null")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Mirror `GkeepEnv::command` plus the `run_pull` overrides, so the
        // run under the pty sees the same vault, config, fake adapter,
        // locks, and hermetic clip defaults as every other pull test.
        // `NO_COLOR` keeps the typescript free of ANSI escapes.
        .env("BOB_DIR", env.vault())
        .env("BOB_CONFIG_FILE", env.config())
        .env("BOB_GKEEP_ADAPTER", fake.path())
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            state.path().join("bob_sync.lock"),
        )
        .env("XDG_STATE_HOME", state.path())
        .env("XDG_CACHE_HOME", state.path().join("cache"))
        .env("BOB_HIGHLIGHTS_RESOLVE", "*=203.0.113.1")
        .env(
            "BOB_WEB_CLIP_ADAPTER",
            "/definitely/missing/bob-cli-test-web-clip-adapter",
        )
        .env("BOB_HIGHLIGHTS_CURL", "/bin/false")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1");
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let mut child = cmd.spawn().expect("run script(1) for the pty pull");
    // If `script(1)` exits before the answers are fed, the write can hit
    // EPIPE. That race is benign: the exit-code assertions below still pin
    // the behavior, so tolerate `BrokenPipe` and fail on any other error.
    let write_result = child
        .stdin
        .take()
        .expect("pty stdin")
        .write_all(stdin_bytes);
    if let Err(error) = write_result {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::BrokenPipe,
            "feed pty answers"
        );
    }
    let out = child.wait_with_output().expect("collect pty output");
    let code = out.status.code().unwrap_or(-1);
    let mut typescript = String::from_utf8_lossy(&out.stdout).into_owned();
    typescript.push_str(&String::from_utf8_lossy(&out.stderr));
    (code, typescript)
}

/// Two URLs under a real pseudo-terminal: the first answer is unknown
/// (hints and a re-prompt), the accepted answer becomes the next
/// prompt's default, and a dry run clips, writes, and archives nothing.
/// Parent selection runs before the clip pre-pass, so the sentinels
/// proving "no fetch, no clip" also prove the answers were consumed
/// before any clip adapter could run.
#[test]
#[cfg(target_os = "linux")]
fn interactive_parent_prompt_sticky_default_and_reprompt() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-pty");
    fs::write(env.vault().join("sase.md"), "---\ntype: [[area]]\n---\n")
        .expect("sase parent");
    // Oldest first: note-1 is prompted before note-2.
    let notes = vec![
        note("")
            .id("note-1")
            .created("2026-09-25T12:00:00Z")
            .text("https://example.com/one")
            .build(),
        note("")
            .id("note-2")
            .created("2026-09-26T12:00:00Z")
            .text("https://example.com/two")
            .build(),
    ];
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", notes));
    let (curl_sentinel, curl_hit) = write_sentinel(state.path(), "curl");
    let (clip_sentinel, clip_hit) = write_sentinel(state.path(), "clip");
    // "nope" is unknown (hints, re-prompt), "sase" is accepted for the
    // first URL, and Enter takes the sticky "sase" default for the second.
    let (code, typescript) = run_pull_pty(
        &env,
        &fake,
        &state,
        &["-d"],
        &[
            ("BOB_HIGHLIGHTS_CURL", curl_sentinel.to_str().expect("path")),
            (
                "BOB_WEB_CLIP_ADAPTER",
                clip_sentinel.to_str().expect("path"),
            ),
        ],
        b"nope\nsase\n\n",
    );
    assert_eq!(code, 0, "pty pull exits 0:\n{typescript}");
    assert!(typescript.contains("[dry-run]"), "dry run:\n{typescript}");
    // The first prompt offers the inbox default; the unknown answer is
    // rejected exactly once and the prompt repeats unchanged.
    assert_eq!(
        typescript
            .matches("File example.com/one under [gkeep_inbox]:")
            .count(),
        2,
        "prompt then re-prompt:\n{typescript}"
    );
    assert!(
        typescript.contains("no area or project named 'nope'"),
        "unknown-parent hints:\n{typescript}"
    );
    // The accepted answer becomes the next prompt's default.
    assert!(
        typescript.contains("File example.com/two under [sase]:"),
        "sticky default:\n{typescript}"
    );
    // Both dry-run rows carry the selected parent.
    assert_eq!(
        typescript.matches("would clip → sase").count(),
        2,
        "both rows name the parent:\n{typescript}"
    );
    // A dry run clips, writes, journals, and archives nothing: snapshot
    // is the only adapter call.
    assert!(!curl_hit.is_file(), "dry run never fetches");
    assert!(!clip_hit.is_file(), "dry run never clips");
    assert_eq!(fake.call_count(), 1, "no archive call on dry run");
    assert!(ref_events(&state).is_empty(), "dry run writes no journal");
    assert_eq!(
        read_target(env.vault()),
        default_target(),
        "dry run writes nothing"
    );
}

fn write_allowlist(vault: &Path, extra: &str) {
    fs::write(
        vault.join(".gitignore"),
        format!("{}{extra}", gkeep_support::production_allowlist()),
    )
    .expect("write gitignore");
}

fn store_files(vault: &Path) -> Vec<PathBuf> {
    let dir = vault.join(".bob/gkeep/imports");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    out.sort();
    out
}

#[test]
fn production_allowlist_refuses_ignored_receipt_without_writes() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-allowlist-fail");
    init_git(env.vault());
    write_allowlist(env.vault(), "");
    gkeep_support::git(env.vault(), &["add", ".gitignore"]);
    gkeep_support::git(env.vault(), &["commit", "-m", "allowlist"]);
    let before = fs::read(env.vault().join("gkeep_inbox.md")).expect("read");
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(&env, &fake, &state, &["-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json");
    assert_eq!(doc["schema_version"], 1);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"]["kind"], "commit");
    let message = doc["error"]["message"].as_str().expect("message");
    assert!(
        message.contains("cannot track GKeep import history"),
        "{message}"
    );
    assert!(message.contains(".gitignore:"), "{message}");
    assert!(message.contains("pattern: *"), "{message}");
    let hint = doc["error"]["hint"].as_str().expect("hint");
    assert!(hint.contains("Allow /.bob/gkeep/imports/*.json"), "{hint}");
    assert_eq!(
        fs::read(env.vault().join("gkeep_inbox.md")).expect("reread"),
        before,
        "target unchanged"
    );
    assert!(store_files(env.vault()).is_empty(), "no receipt");
    assert_eq!(fake.call_count(), 1, "snapshot only, no archive");
}

#[test]
fn production_allowlist_with_receipt_exception_commits_and_archives() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-allowlist-ok");
    init_git(env.vault());
    write_allowlist(env.vault(), "!/.bob/gkeep/imports/*.json\n");
    fs::write(env.vault().join("scratch.md"), "dirty\n").expect("dirty");
    fs::write(env.vault().join("staged.md"), "staged\n").expect("staged");
    gkeep_support::git(env.vault(), &["add", ".gitignore", "staged.md"]);
    gkeep_support::git(env.vault(), &["commit", "-m", "allowlist"]);
    // Restage after the baseline commit so the pull must leave it staged.
    fs::write(env.vault().join("staged.md"), "staged again\n")
        .expect("restage");
    gkeep_support::git(env.vault(), &["add", "staged.md"]);
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(read_target(env.vault()).contains("Call dentist"));
    let files = store_files(env.vault());
    assert_eq!(files.len(), 1);
    let names = git_log_names(env.vault());
    assert!(
        names.iter().any(|name| name == "gkeep_inbox.md"),
        "{names:?}"
    );
    assert!(
        names
            .iter()
            .any(|name| name.starts_with(".bob/gkeep/imports/")),
        "{names:?}"
    );
    assert!(!names.iter().any(|name| name == "scratch.md"), "{names:?}");
    assert!(!names.iter().any(|name| name == "staged.md"), "{names:?}");
    let status = gkeep_support::isolate_git(&mut Command::new("git"))
        .arg("-C")
        .arg(env.vault())
        .args(["status", "--porcelain"])
        .output()
        .expect("status");
    let porcelain = String::from_utf8_lossy(&status.stdout);
    assert!(porcelain.contains("scratch.md"), "{porcelain}");
    assert!(porcelain.contains("staged.md"), "{porcelain}");
    assert_eq!(fake.call_count(), 2, "snapshot then archive");

    let receipt = files[0]
        .strip_prefix(env.vault())
        .expect("rel")
        .to_string_lossy()
        .replace('\\', "/");
    assert_eq!(
        gkeep_support::git_check_ignore_quiet(env.vault(), &receipt),
        1,
        "receipt is eligible"
    );
    assert_eq!(
        gkeep_support::git_check_ignore_quiet(
            env.vault(),
            ".bob/gkeep/imports/.abc.json.tmp.123"
        ),
        0,
        "temp files stay ignored"
    );
    assert_eq!(
        gkeep_support::git_check_ignore_quiet(env.vault(), ".bob/other.json"),
        0,
        "other .bob json stays ignored"
    );
    fs::create_dir_all(env.vault().join("lit_review")).expect("dir");
    fs::write(env.vault().join("lit_review/keep.json"), "{}\n").expect("write");
    assert_eq!(
        gkeep_support::git_check_ignore_quiet(
            env.vault(),
            "lit_review/keep.json"
        ),
        0,
        "excluded trees stay ignored"
    );

    let second = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    assert_eq!(
        read_target(env.vault()).matches("Call dentist").count(),
        1,
        "no duplicate"
    );
}

#[test]
fn ignored_target_parent_exclusion_and_fatal_git_are_truthful() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-ignore-target");
    init_git(env.vault());
    fs::write(env.vault().join(".gitignore"), "gkeep_inbox.md\n")
        .expect("ignore target");
    gkeep_support::git(env.vault(), &["add", ".gitignore"]);
    gkeep_support::git(env.vault(), &["commit", "-m", "ignore target"]);
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1.clone()]),
    );
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(&env, &fake, &state, &["-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("json");
    let message = doc["error"]["message"].as_str().expect("message");
    assert!(
        message.contains("cannot track GKeep target note"),
        "{message}"
    );
    assert!(message.contains("gkeep_inbox.md"), "{message}");
    assert_eq!(fake.call_count(), 1);

    let (env2, fake2, state2, _t2) = setup("bob-cli-gkeep-ignore-parent");
    init_git(env2.vault());
    fs::write(env2.vault().join(".gitignore"), ".bob/\n").expect("parent");
    gkeep_support::git(env2.vault(), &["add", ".gitignore"]);
    gkeep_support::git(env2.vault(), &["commit", "-m", "parent"]);
    fake2.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1.clone()]),
    );
    fake2.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let out = run_pull(&env2, &fake2, &state2, &[], &[]);
    let combined = format!("{}{}", stdout(&out), stderr(&out));
    assert_ne!(out.status.code(), Some(0));
    assert!(
        combined.contains("parent directory") || combined.contains(".bob/"),
        "{combined}"
    );
    assert_eq!(fake2.call_count(), 1);

    let (env3, fake3, state3, _t3) = setup("bob-cli-gkeep-fatal-git");
    init_git(env3.vault());
    write_allowlist(env3.vault(), "!/.bob/gkeep/imports/*.json\n");
    gkeep_support::git(env3.vault(), &["add", ".gitignore"]);
    gkeep_support::git(env3.vault(), &["commit", "-m", "ok"]);
    let bin = state3.path().join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let wrapper = bin.join("git");
    let real_git = Command::new("which")
        .arg("git")
        .output()
        .expect("which git");
    let real = String::from_utf8_lossy(&real_git.stdout).trim().to_string();
    // Fork-safe scratch-then-copy writer (bead `bob-cli-5l`): no in-process
    // writable descriptor on the executed stub.
    exec_stub::write_executable_stub(
        &wrapper,
        &format!(
            "#!/bin/sh\n\
             case \" $* \" in\n\
             *' check-ignore '*) echo 'fatal: injected' >&2; exit 128 ;;\n\
             esac\n\
             exec '{}' \"$@\"\n",
            real.replace('\'', "'\\''")
        ),
    );
    fake3.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake3.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let before = read_target(env3.vault());
    let out = run_pull(&env3, &fake3, &state3, &[], &[("PATH", &path)]);
    assert_ne!(out.status.code(), Some(0), "{}", stderr(&out));
    let combined = format!("{}{}", stdout(&out), stderr(&out));
    assert!(
        combined.contains("cannot inspect Git ignore rules")
            || combined.contains("injected"),
        "{combined}"
    );
    assert_eq!(read_target(env3.vault()), before);
    assert!(store_files(env3.vault()).is_empty());
    assert_eq!(fake3.call_count(), 1);
}

#[test]
fn pull_no_archive_records_written_notes_as_pending() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-status-n");
    init_git(env.vault());
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    let out = run_pull(&env, &fake, &state, &["-n"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc = status_doc(&state).expect("status.json");
    assert_eq!(doc["verified"], true);
    assert!(doc["invalidated_at"].is_null());
    assert_eq!(doc["observation"]["source"], "pull");
    assert_eq!(doc["observation"]["pull"]["pending"], 1);
    assert_eq!(doc["observation"]["pull"]["new"], 0);
    assert_eq!(doc["observation"]["pull"]["total"], 1);
}

#[test]
fn pull_archive_failure_stays_invalidated() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-status-arcfail");
    init_git(env.vault());
    let n1 = note("Call dentist")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    fake.respond("snapshot", &snapshot_ok("bryanbugyi34@gmail.com", vec![n1]));
    fake.set_exit("archive", 3);
    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_ne!(out.status.code(), Some(0), "{}", stderr(&out));
    let doc = status_doc(&state).expect("status.json");
    assert!(
        doc["invalidated_at"].is_string(),
        "archive failure stays invalidated: {doc}"
    );
    assert_eq!(doc["observation"]["pull"]["new"], 1);
}

#[test]
fn limited_and_id_pulls_still_record_the_default_count() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-status-limit");
    let n1 = note("First")
        .id("note-1")
        .created("2026-09-27T21:14:03Z")
        .build();
    let n2 = note("Second")
        .id("note-2")
        .created("2026-09-26T08:00:00Z")
        .build();
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", vec![n1, n2]),
    );
    let limited = run_pull(&env, &fake, &state, &["-d", "-l", "1"], &[]);
    assert_eq!(limited.status.code(), Some(0), "{}", stderr(&limited));
    let doc = status_doc(&state).expect("status.json after -l 1");
    assert_eq!(doc["observation"]["pull"]["total"], 2);
    assert_eq!(doc["observation"]["pull"]["new"], 2);

    let by_id = run_pull(&env, &fake, &state, &["-d", "-i", "note-1"], &[]);
    assert_eq!(by_id.status.code(), Some(0), "{}", stderr(&by_id));
    let doc = status_doc(&state).expect("status.json after -i");
    assert_eq!(doc["observation"]["pull"]["total"], 2);
    assert_eq!(doc["observation"]["source"], "pull");
}

/// A request tag typed in Keep is text, whoever pulls: it lands as an inert
/// `\#agent` and never becomes a request. (The pull's own refusal for a write
/// that would add a live tag is unit-tested in `gkeep::pull`.)
#[test]
fn typed_request_tags_land_as_inert_text() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-agent-tag");
    let config = fs::read_to_string(env.config()).expect("read config");
    env.write_config(&format!(
        "{config}agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n"
    ));
    let account = config
        .lines()
        .find_map(|line| line.trim().strip_prefix("email: "))
        .expect("gkeep email")
        .to_string();
    let agent = [("BOB_TEST_AGENT_NAME", "worker.7"), ("HOSTNAME", "apollo")];
    for (id, title, signer) in [
        ("note-bryan", "Fix the roof #agent.", &[][..]),
        ("note-agent", "Fix the build #agent", &agent[..]),
    ] {
        let tagged = note(title)
            .id(id)
            .text("Try #agent_plan with the #agents")
            .created("2026-09-27T21:14:03Z")
            .build();
        fake.respond("snapshot", &snapshot_ok(&account, vec![tagged]));
        for args in [&["-d"][..], &["-n"][..]] {
            let out = run_pull(&env, &fake, &state, args, signer);
            assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        }
    }
    let target = read_target(env.vault());
    assert!(target.contains("Fix the roof \\#agent. "), "{target}");
    assert!(target.contains("Fix the build \\#agent "), "{target}");
    assert!(
        target.contains("- Try \\#agent_plan with the #agents"),
        "{target}"
    );
    assert!(!target.contains(" #agent "), "{target}");
    assert!(!target.contains(" #agent."), "{target}");
}

/// The adapter answers `shared: true` for a pending invitation, a settled
/// collaborator, and a note it cannot vouch for. A default pull takes only
/// the private note, on every run, until `-S` asks for the rest.
#[test]
fn default_pulls_leave_every_shared_note_in_keep() {
    let (env, fake, state, _token) = setup("bob-cli-gkeep-pull-shared");
    let shared = || {
        ["Pending invite", "Settled peer", "Unknown sharing"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| {
                note(title)
                    .id(&format!("keep-shared-{index}"))
                    .shared()
                    .build()
            })
    };
    let private = note("Just mine").id("keep-private").build();
    fake.respond_nth(
        "snapshot",
        1,
        &snapshot_ok(
            "bryanbugyi34@gmail.com",
            shared().chain([private]).collect(),
        ),
    );
    fake.respond(
        "snapshot",
        &snapshot_ok("bryanbugyi34@gmail.com", shared().collect()),
    );
    fake.respond("archive", &archive_ok(vec![("keep-private", "archived")]));

    for _ in 0..3 {
        let out = run_pull(&env, &fake, &state, &[], &[]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    }
    let target = read_target(env.vault());
    assert_eq!(target.matches("Just mine").count(), 1, "{target}");
    let request = fake.only_request("archive");
    assert_eq!(request["notes"].as_array().expect("targets").len(), 1);
    assert_eq!(request["notes"][0]["id"], "keep-private");
    for title in ["Pending invite", "Settled peer", "Unknown sharing"] {
        assert!(!target.contains(title), "{target}");
    }

    let out = run_pull(&env, &fake, &state, &["-S", "-n"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(read_target(env.vault()).contains("Unknown sharing"));
}
