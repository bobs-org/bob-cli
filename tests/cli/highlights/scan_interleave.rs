//! Deterministic adversarial interleavings for the narrow scan lock window.
//!
//! Pause points are handshake-bounded (`BOB_REF_SCAN_TEST_*`): the child
//! writes `<seq>:<stage>` and waits until the go file contains that seq.
//! Subprocesses are reaped on drop. Lock paths and hooks stay inside the
//! temporary vault.

use super::overwrite_recovery;
use crate::support::*;
use fs2::FileExt;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Output, Stdio};
use std::time::{Duration, Instant};

const SCAN_JSON_NOW: &str = "2026-11-17 12:00:00";
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

struct Handshake {
    ready: PathBuf,
    go: PathBuf,
}

impl Handshake {
    fn new(dir: &Path, name: &str) -> Self {
        let root = dir.join(name);
        fs::create_dir_all(&root).expect("handshake dir");
        Self {
            ready: root.join("ready"),
            go: root.join("go"),
        }
    }
}

struct SpawnedScan {
    child: Option<Child>,
}

impl SpawnedScan {
    fn wait(mut self) -> Output {
        self.child
            .take()
            .expect("spawned scan")
            .wait_with_output()
            .expect("wait for scan")
    }

    fn wait_pause(&mut self, hs: &Handshake, seq: usize) -> String {
        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        loop {
            if let Ok(body) = fs::read_to_string(&hs.ready)
                && body.starts_with(&format!("{seq}:"))
            {
                return body;
            }
            if let Some(child) = self.child.as_mut()
                && child.try_wait().expect("poll scan child").is_some()
            {
                let output = self
                    .child
                    .take()
                    .expect("exited scan child")
                    .wait_with_output()
                    .expect("collect exited scan output");
                panic!(
                    "scan exited before handshake sequence {seq}:\n{}",
                    format_output(&output)
                );
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for scan handshake sequence {seq}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for SpawnedScan {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct ScanEnv {
    vault: PathBuf,
    state: PathBuf,
    lock: PathBuf,
}

fn wait_until(timeout: Duration, what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what} after {timeout:?}");
}

fn wait_pause(hs: &Handshake, seq: usize) -> String {
    wait_until(
        HANDSHAKE_TIMEOUT,
        &format!("scan handshake sequence {seq}"),
        || {
            fs::read_to_string(&hs.ready)
                .ok()
                .is_some_and(|body| body.starts_with(&format!("{seq}:")))
        },
    );
    fs::read_to_string(&hs.ready).expect("read ready")
}

fn resume(hs: &Handshake, seq: usize) {
    fs::write(&hs.go, seq.to_string()).expect("write go");
}

fn scan_receipt_path(state: &Path) -> PathBuf {
    state.join("bob-cli/ref/last-scan.json")
}

fn open_lock_file(path: &Path) -> std::fs::File {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("lock dir");
    }
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .unwrap_or_else(|error| panic!("open lock {}: {error}", path.display()))
}

fn hold_exclusive_lock(path: &Path) -> std::fs::File {
    let file = open_lock_file(path);
    wait_until(
        HANDSHAKE_TIMEOUT,
        &format!("exclusive lock {}", path.display()),
        || file.try_lock_exclusive().is_ok(),
    );
    file
}

fn hold_scan_writer_lock(state: &Path) -> std::fs::File {
    hold_exclusive_lock(&state.join("bob-cli/ref/scan.lock"))
}

fn hold_vault_maintenance_lock(path: &Path) -> std::fs::File {
    hold_exclusive_lock(path)
}

fn try_lock_exclusive(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    file.try_lock_exclusive()?;
    Ok(file)
}

fn scan_json_stdout(output: &Output) -> Value {
    let text = stdout(output);
    assert_eq!(
        text.lines().count(),
        1,
        "JSON stdout must be exactly one line:\n{}",
        format_output(output)
    );
    serde_json::from_str(text.trim()).expect("stdout must parse as JSON")
}

fn write_marker_pdf(path: &Path, title: &str) {
    write_highlights_pdf(
        path,
        &format!("- status: wip\n- parent: obsidian\n- title: {title}\n"),
    );
}

fn apply_scan_env<'a>(
    command: &'a mut std::process::Command,
    env: &ScanEnv,
) -> &'a mut std::process::Command {
    command
        .env("BOB_DIR", &env.vault)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .env("XDG_STATE_HOME", &env.state)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &env.lock)
        .env("BOB_REF_SCAN_LOCK_WAIT_SECONDS", "0")
}

fn run_scan(env: &ScanEnv, extra: &[&str]) -> Output {
    let mut command = bob_command();
    command.arg("ref").arg("scan");
    for arg in extra {
        command.arg(arg);
    }
    apply_scan_env(&mut command, env)
        .output()
        .expect("run ref scan")
}

fn spawn_scan(
    env: &ScanEnv,
    extra: &[&str],
    hs: &Handshake,
    pause: &str,
    pause_every: bool,
    plan_log: Option<&Path>,
) -> SpawnedScan {
    let mut command = bob_command();
    command.arg("ref").arg("scan");
    for arg in extra {
        command.arg(arg);
    }
    apply_scan_env(&mut command, env)
        .env("BOB_REF_SCAN_TEST_PAUSE", pause)
        .env("BOB_REF_SCAN_TEST_READY", &hs.ready)
        .env("BOB_REF_SCAN_TEST_GO", &hs.go)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if pause_every {
        command.env("BOB_REF_SCAN_TEST_PAUSE_EVERY", "1");
    }
    if let Some(log) = plan_log {
        command.env("BOB_REF_SCAN_TEST_PLAN_LOG", log);
    }
    SpawnedScan {
        child: Some(command.spawn().expect("spawn ref scan")),
    }
}

fn assert_no_lock_wait(output: &Output) {
    let err = stderr(output);
    assert!(
        !err.contains("waiting for another bob ref scan to finish")
            && !err.contains("waiting for another vault maintenance run"),
        "scan must not wait on either lock:\n{}",
        format_output(output)
    );
}

fn write_textbundle_with_asset(pdf: &Path, title: &str, asset_bytes: &[u8]) {
    write_textbundle(pdf, title, asset_bytes, "text.md", None);
}

fn write_textbundle(
    pdf: &Path,
    title: &str,
    asset_bytes: &[u8],
    text_file: &str,
    comment: Option<&str>,
) {
    write_marker_pdf(pdf, title);
    let bundle = pdf.with_extension("textbundle");
    let sidecar = bundle.join(text_file);
    let asset = bundle.join("assets/figure.png");
    let comment_block = comment
        .map(|text| format!("\nComment: {text}.\n"))
        .unwrap_or_default();
    write_file(
        &sidecar,
        &format!(
            "\
## Page 1

- status: wip
- parent: obsidian

---

![{title} figure](assets/figure.png)
{comment_block}"
        ),
    );
    fs::create_dir_all(asset.parent().expect("asset parent"))
        .expect("asset dir");
    fs::write(&asset, asset_bytes).expect("write asset");
}

fn spawn_scan_extra(
    env: &ScanEnv,
    extra: &[&str],
    hs: &Handshake,
    pause: &str,
    extra_env: &[(&str, &std::ffi::OsStr)],
) -> SpawnedScan {
    let mut command = bob_command();
    command.arg("ref").arg("scan");
    for arg in extra {
        command.arg(arg);
    }
    apply_scan_env(&mut command, env)
        .env("BOB_REF_SCAN_TEST_PAUSE", pause)
        .env("BOB_REF_SCAN_TEST_READY", &hs.ready)
        .env("BOB_REF_SCAN_TEST_GO", &hs.go)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in extra_env {
        command.env(key, value);
    }
    SpawnedScan {
        child: Some(command.spawn().expect("spawn ref scan")),
    }
}

fn edit_at_pause(
    env: &ScanEnv,
    temp: &Path,
    pause: &str,
    extra_env: &[(&str, &std::ffi::OsStr)],
    edit: impl FnOnce(),
) -> std::process::Output {
    let hs = Handshake::new(temp, "hs");
    let child = spawn_scan_extra(env, &["-f", "json"], &hs, pause, extra_env);
    wait_pause(&hs, 1);
    edit();
    resume(&hs, 1);
    child.wait()
}

fn assert_inputs_changed_or_imported(
    output: &std::process::Output,
    note: &Path,
    before: &str,
    imported_needle: &str,
) {
    assert!(
        output.status.code() == Some(0) || output.status.code() == Some(1),
        "handshake mutation must replan or refuse:\n{}",
        format_output(output)
    );
    let document = scan_json_stdout(output);
    if document.get("error").is_some() {
        assert_eq!(document["error"]["code"], "inputs_changed");
        assert!(
            document["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("scan inputs changed"),
            "{}",
            format_output(output)
        );
        assert_eq!(
            fs::read_to_string(note).expect("note after refusal"),
            before,
            "inputs_changed must not mutate the note"
        );
    } else {
        assert_eq!(output.status.code(), Some(0), "{}", format_output(output));
        let after = fs::read_to_string(note).expect("note after import");
        assert!(
            after.contains(imported_needle),
            "replan must import current bytes:\n{}\nnote:\n{after}",
            format_output(output)
        );
        assert_ne!(after, before, "imported note must change");
    }
}

// --- 1. lock-free no-work under held locks ---

#[test]
fn no_work_scan_succeeds_while_each_lock_is_held() {
    let temp = TempDir::new("bob-cli-scan-interleave-nowork-locks");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("lib/chat/stable.pdf"), "Stable");
    assert_success(&run_scan(&env, &[]));
    let receipt_before =
        fs::read(scan_receipt_path(&env.state)).expect("initial receipt");

    let cases: &[(&str, bool, bool)] = &[
        ("both", true, true),
        ("scan-only", true, false),
        ("maint-only", false, true),
    ];
    for (label, hold_scan, hold_maint) in cases {
        let _scan = hold_scan.then(|| hold_scan_writer_lock(&env.state));
        let _maint = hold_maint.then(|| hold_vault_maintenance_lock(&env.lock));
        let output = run_scan(&env, &["-f", "json"]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{label} no-work json must succeed:\n{}",
            format_output(&output)
        );
        assert_no_lock_wait(&output);
        let document = scan_json_stdout(&output);
        assert_eq!(document["ok"], true, "{label}");
        assert_eq!(document["summary"]["unchanged"], 1, "{label}");
        assert_eq!(
            fs::read(scan_receipt_path(&env.state)).expect("receipt"),
            receipt_before,
            "{label} must leave the sentinel receipt untouched"
        );
    }
}

#[test]
fn no_work_empty_library_and_annotated_assets_ignore_held_locks() {
    let temp = TempDir::new("bob-cli-scan-interleave-nowork-shapes");
    let empty = ScanEnv {
        vault: temp.path().join("empty"),
        state: temp.path().join("empty-state"),
        lock: temp.path().join("empty.lock"),
    };
    fs::create_dir_all(empty.vault.join("lib")).expect("empty lib");
    let _scan = hold_scan_writer_lock(&empty.state);
    let _maint = hold_vault_maintenance_lock(&empty.lock);
    let output = run_scan(&empty, &["-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "empty library no-work:\n{}",
        format_output(&output)
    );
    assert_no_lock_wait(&output);
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["summary"]["pdfs"], 0);
    assert!(
        !scan_receipt_path(&empty.state).exists(),
        "empty no-work must not publish a receipt"
    );

    let annotated = ScanEnv {
        vault: temp.path().join("annotated"),
        state: temp.path().join("annotated-state"),
        lock: temp.path().join("annotated.lock"),
    };
    let pdf = annotated.vault.join("lib/books/figures.pdf");
    write_area_note(&annotated.vault.join("obsidian.md"), "Obsidian");
    write_textbundle_with_asset(&pdf, "Figures", b"synthetic png bytes");
    assert_success(&run_scan(&annotated, &[]));
    let note = annotated.vault.join("ref/books/figures.md");
    let assets = annotated.vault.join("ref/books/figures.assets");
    let note_before = fs::read(&note).expect("note");
    let receipt_before =
        fs::read(scan_receipt_path(&annotated.state)).expect("receipt");
    assert!(assets.is_dir(), "first scan copies image assets");
    let _scan = hold_scan_writer_lock(&annotated.state);
    let _maint = hold_vault_maintenance_lock(&annotated.lock);
    let output = run_scan(&annotated, &["-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "annotated no-work:\n{}",
        format_output(&output)
    );
    assert_no_lock_wait(&output);
    let document = scan_json_stdout(&output);
    assert_eq!(document["summary"]["unchanged"], 1);
    assert_eq!(fs::read(&note).expect("note after"), note_before);
    assert_eq!(
        fs::read(scan_receipt_path(&annotated.state)).expect("receipt after"),
        receipt_before
    );
}

// --- 2. planning stays unlocked; parser does not rerun under locks ---

#[test]
fn planning_pause_lets_maintenance_writer_finish_without_replanning() {
    let temp = TempDir::new("bob-cli-scan-interleave-planning");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("lib/chat/stable.pdf"), "Stable");
    write_marker_pdf(&env.vault.join("lib/chat/fresh.pdf"), "Fresh");
    assert_success(
        &bob_command()
            .arg("ref")
            .arg("sync")
            .arg(env.vault.join("lib/chat/stable.pdf"))
            .env("BOB_DIR", &env.vault)
            .env("XDG_STATE_HOME", &env.state)
            .env("BOB_VAULT_SYNC_LOCK_FILE", &env.lock)
            .output()
            .expect("converge stable pdf"),
    );
    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let sentinel = temp.path().join("maint-writer");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "planning",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    {
        let _held = hold_vault_maintenance_lock(&env.lock);
        fs::write(&sentinel, "wrote").expect("maintenance writer finished");
    }
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(
        output.status.code(),
        Some(0),
        "scan after unlocked planning:\n{}",
        format_output(&output)
    );
    assert!(sentinel.is_file(), "maintenance writer completed mid-plan");
    assert!(env.vault.join("ref/chat/fresh.md").is_file());
    let log = fs::read_to_string(&plan_log).expect("plan log");
    assert!(
        log.lines().any(|line| line.starts_with("locked=0 count=2")),
        "unlocked planning must cover both PDFs:\n{log}"
    );
    assert!(
        log.lines().all(|line| line.starts_with("locked=0")),
        "existing library PDFs must not be parsed again under the locks:\n{log}"
    );
}

// --- 3. lock_busy / scan_busy with real work: no mutation, no receipt ---

fn pending_intake_env(prefix: &str) -> (TempDir, ScanEnv, PathBuf, PathBuf) {
    let temp = TempDir::new(prefix);
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    let source = env.vault.join("xlib/chat/queued.pdf");
    write_marker_pdf(&source, "Queued");
    let note = env.vault.join("ref/chat/queued.md");
    (temp, env, source, note)
}

#[test]
fn pending_work_lock_busy_beats_scan_busy_and_writes_nothing() {
    let (_temp, env, source, note) =
        pending_intake_env("bob-cli-scan-interleave-lock-order");
    let _scan = hold_scan_writer_lock(&env.state);
    let _maint = hold_vault_maintenance_lock(&env.lock);
    let output = run_scan(&env, &["-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "lock_busy");
    assert_eq!(
        document["error"]["hint"],
        "vault-sync, nightly, or rename held the maintenance lock; wait for it to finish, then scan again"
    );
    assert!(
        document["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains(path_str(&env.lock)),
        "lock_busy names the lock path:\n{}",
        format_output(&output)
    );
    assert!(source.is_file(), "intake must not move on lock_busy");
    assert!(!note.exists(), "note must not be written on lock_busy");
    assert!(
        !scan_receipt_path(&env.state).exists(),
        "lock_busy must not write a receipt"
    );
}

#[test]
fn pending_work_scan_busy_writes_nothing() {
    let (_temp, env, source, note) =
        pending_intake_env("bob-cli-scan-interleave-scan-busy");
    let _scan = hold_scan_writer_lock(&env.state);
    let output = run_scan(&env, &["-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "scan_busy");
    assert_eq!(
        document["error"]["message"],
        "another bob ref scan is still running"
    );
    assert_eq!(
        document["error"]["hint"],
        "wait for it to finish, then scan again"
    );
    assert!(source.is_file());
    assert!(!note.exists());
    assert!(!scan_receipt_path(&env.state).exists());
}

#[test]
fn pending_work_human_lock_errors_match_json() {
    let (_temp, env, source, _note) =
        pending_intake_env("bob-cli-scan-interleave-human-busy");
    let _maint = hold_vault_maintenance_lock(&env.lock);
    let output = run_scan(&env, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let err = stderr(&output);
    assert!(
        err.contains("waiting for another vault maintenance run…")
            && err.contains("could not acquire the vault maintenance lock")
            && err.contains(path_str(&env.lock)),
        "human lock_busy shape:\n{}",
        format_output(&output)
    );
    assert!(source.is_file());
    assert!(!scan_receipt_path(&env.state).exists());
}

// --- 4. stale inputs between prepare and acquire ---

#[test]
fn stale_inputs_after_prepare_replans_or_refuses() {
    let temp = TempDir::new("bob-cli-scan-interleave-stale-inputs");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/live.pdf");
    write_textbundle_with_asset(&pdf, "Live", b"asset-v1");
    assert_success(&run_scan(&env, &[]));
    let note = env.vault.join("ref/chat/live.md");
    let original = fs::read_to_string(&note).expect("note");
    write_file(&note, &original.replace("title: Live", "title: Live Edit"));

    let hs = Handshake::new(temp.path(), "hs");
    let hook_log = temp.path().join("hook.log");
    let script = temp.path().join("pre-scan");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\nprintf hook >> {}\n",
            shell_single_quote(path_str(&hook_log))
        ),
    );
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        &format!(
            "highlights:\n  pre_scan_hook: {}\n",
            shell_single_quote(path_str(&script))
        ),
    );

    let child = {
        let mut command = bob_command();
        command.arg("ref").arg("scan").arg("-f").arg("json");
        apply_scan_env(&mut command, &env)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_REF_SCAN_TEST_PAUSE", "after_prepare")
            .env("BOB_REF_SCAN_TEST_READY", &hs.ready)
            .env("BOB_REF_SCAN_TEST_GO", &hs.go)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        SpawnedScan {
            child: Some(command.spawn().expect("spawn")),
        }
    };
    wait_pause(&hs, 1);
    write_marker_pdf(&pdf, "Live annotations changed");
    write_file(&note, &format!("{original}\n# extra heading\n"));
    write_file(
        &pdf.with_extension("textbundle").join("text.md"),
        "\
## Page 1

- status: wip
- parent: obsidian

---

> sidecar changed
",
    );
    write_marker_pdf(&env.vault.join("lib/chat/added.pdf"), "Added");
    let parent = fs::read_to_string(env.vault.join("obsidian.md"))
        .unwrap_or_else(|_| {
            "---\ntype: \"[[area]]\"\n---\n\n# Obsidian\n".into()
        });
    if let Some(task) = parent.lines().find(|line| line.contains("#ref")) {
        write_file(
            &env.vault.join("elsewhere.md"),
            &format!("---\ntype: \"[[area]]\"\n---\n\n# Elsewhere\n\n{task}\n"),
        );
        let stripped = parent
            .lines()
            .filter(|line| !line.contains("#ref"))
            .collect::<Vec<_>>()
            .join("\n");
        write_file(&env.vault.join("obsidian.md"), &format!("{stripped}\n"));
    }
    resume(&hs, 1);
    let output = child.wait();
    assert!(
        output.status.code() == Some(0) || output.status.code() == Some(1),
        "stale inputs must replan or refuse, never hang:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    if document.get("error").is_some() {
        assert_eq!(
            document["error"]["code"],
            "inputs_changed",
            "{}",
            format_output(&output)
        );
        assert!(
            document["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("scan inputs changed"),
            "persistent churn names a rerun:\n{}",
            format_output(&output)
        );
    } else {
        assert_eq!(
            document["ok"],
            output.status.success(),
            "report envelope ok must match the exit:\n{}",
            format_output(&output)
        );
        assert!(
            env.vault.join("ref/chat/live.md").is_file(),
            "fresh plan must keep a well-formed note:\n{}",
            format_output(&output)
        );
        let created = document["summary"]["created"].as_u64().unwrap_or(0);
        let updated = document["summary"]["updated"].as_u64().unwrap_or(0);
        let failures = document["summary"]["failures"].as_u64().unwrap_or(0);
        assert!(
            created + updated + failures > 0,
            "edits must not be classified stale no-work:\n{}",
            format_output(&output)
        );
    }
    let hook = fs::read_to_string(&hook_log).unwrap_or_default();
    assert_eq!(hook.matches("hook").count(), 1, "hook runs once: {hook}");
}

#[test]
fn lock_stale_sidecar_edit_refreshes_only_its_pdf() {
    // An edit landing between preparation and lock acquisition must refresh
    // only its owning PDF outside the writer locks; the latest bytes reach
    // the output and the unrelated PDF is never reparsed.
    let temp = TempDir::new("bob-cli-scan-interleave-lock-subset");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let first = env.vault.join("lib/chat/first.pdf");
    let second = env.vault.join("lib/chat/second.pdf");
    write_textbundle(
        &first,
        "First",
        b"first-asset",
        "text.md",
        Some("Old first"),
    );
    write_textbundle(
        &second,
        "Second",
        b"second-asset",
        "text.md",
        Some("Stable second"),
    );

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "after_prepare",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    let sidecar = first.with_extension("textbundle").join("text.md");
    let body = fs::read_to_string(&sidecar).expect("first sidecar");
    fs::write(
        &sidecar,
        same_length_replace(&body, "Old first", "New first"),
    )
    .expect("edit first sidecar between prepare and lock");
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    assert!(
        fs::read_to_string(env.vault.join("ref/chat/first.md"))
            .expect("first ref note")
            .contains("New first"),
        "lock-window refresh must import the latest sidecar text"
    );
    assert!(!fs::read_to_string(env.vault.join("ref/chat/second.md"))
        .expect("second ref note")
        .contains("New first"));
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        2,
        "one initial and one lock-window subset plan: {plan_log}"
    );
    assert!(lines[0].starts_with("locked=0 count=2 "), "{plan_log}");
    assert_eq!(
        lines[1],
        format!("locked=0 count=1 {}", first.display()),
        "only the changed PDF is reparsed, outside the locks"
    );
}

#[test]
fn lock_stale_daily_edit_finalizes_without_reparsing() {
    // An unrelated daily edit landing between preparation and lock
    // acquisition must converge through shared finalization only: no PDF is
    // reparsed and the new daily task still dedupes the annotation draft.
    let temp = TempDir::new("bob-cli-scan-interleave-lock-finalization");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let first = env.vault.join("lib/chat/first.pdf");
    write_textbundle(
        &first,
        "First",
        b"first-asset",
        "text.md",
        Some("#task New follow up"),
    );
    write_marker_pdf(&env.vault.join("lib/chat/second.pdf"), "Second");
    let daily = env.vault.join("2026/day.md");
    write_file(&daily, "before\n");

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "after_prepare",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    fs::write(&daily, "after!\n\n- [ ] #task New follow up\n")
        .expect("edit existing daily note between prepare and lock");
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let document = scan_json_stdout(&output);
    assert_eq!(document["summary"]["created"], 2);
    let first_note = fs::read_to_string(env.vault.join("ref/chat/first.md"))
        .expect("first ref note");
    assert!(
        !first_note
            .lines()
            .any(|line| line.starts_with("- [ ] #task New follow up")),
        "shared finalization must see the new daily task and skip its duplicate:\n{first_note}"
    );
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        1,
        "finalization-only lock refresh parses no PDFs: {plan_log}"
    );
    assert!(
        lines[0].starts_with("locked=0 count=2 "),
        "only the initial full pass should plan PDFs:\n{plan_log}"
    );
}

#[test]
fn repeated_churn_after_prepare_terminates() {
    // Every lock acquisition revalidates on the shared invocation budget
    // (four subset refreshes plus one full rebuild). Sustained PDF churn at
    // each reacquisition must exhaust that budget and terminate with
    // inputs_changed instead of retrying forever.
    let temp = TempDir::new("bob-cli-scan-interleave-churn");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("lib/chat/churn.pdf"), "Churn");
    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_lock",
        true,
        Some(&plan_log),
    );
    // Four subset refreshes plus one full rebuild: the first five stale
    // lock validations each consume one allowance, and the sixth finds both
    // allowances spent and refuses.
    for seq in 1..=6 {
        wait_pause(&hs, seq);
        write_marker_pdf(
            &env.vault.join("lib/chat/churn.pdf"),
            &format!("Churn v{}", seq + 1),
        );
        resume(&hs, seq);
    }
    let output = child.wait();
    assert_eq!(
        output.status.code(),
        Some(1),
        "repeated churn must terminate:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "inputs_changed");
    assert!(
        document["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("rerun bob ref scan"),
        "{}",
        format_output(&output)
    );
    assert!(
        !scan_receipt_path(&env.state).exists(),
        "abandoned retry must not publish an intermediate receipt"
    );
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        6,
        "initial plan + four lock-window subset passes + one full rebuild:\n{plan_log}"
    );
    assert!(
        lines
            .iter()
            .all(|line| line.starts_with("locked=0 count=1 ")),
        "every lock-window refresh plans outside writer locks:\n{plan_log}"
    );
}

// --- 5. two scans, one intake; paired note stays locked ---

#[test]
fn two_scans_one_queued_pdf_only_one_intakes() {
    let temp = TempDir::new("bob-cli-scan-interleave-two-scans");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    let source = env.vault.join("xlib/chat/race.pdf");
    write_marker_pdf(&source, "Race");
    write_file(
        &source.with_extension("md"),
        "\
## Page 1

- status: wip
- parent: obsidian

---

> sidecar quote.
",
    );
    write_file(&source.with_extension("mp3"), "fake-mp3");
    let hs_a = Handshake::new(temp.path(), "a");
    let hs_b = Handshake::new(temp.path(), "b");
    let a =
        spawn_scan(&env, &["-f", "json"], &hs_a, "after_prepare", false, None);
    let b =
        spawn_scan(&env, &["-f", "json"], &hs_b, "after_prepare", false, None);
    wait_pause(&hs_a, 1);
    wait_pause(&hs_b, 1);
    resume(&hs_a, 1);
    let out_a = a.wait();
    assert_eq!(
        out_a.status.code(),
        Some(0),
        "first scan:\n{}",
        format_output(&out_a)
    );
    resume(&hs_b, 1);
    let out_b = b.wait();
    assert_eq!(
        out_b.status.code(),
        Some(0),
        "second scan:\n{}",
        format_output(&out_b)
    );
    let dest = env.vault.join("lib/chat/race.pdf");
    let note = env.vault.join("ref/chat/race.md");
    assert!(dest.is_file());
    assert!(dest.with_extension("md").is_file());
    assert!(dest.with_extension("mp3").is_file());
    assert!(note.is_file());
    assert!(!source.exists());
    let doc_a = scan_json_stdout(&out_a);
    let doc_b = scan_json_stdout(&out_b);
    let created_a = doc_a["summary"]["created"].as_u64().unwrap_or(0);
    let created_b = doc_b["summary"]["created"].as_u64().unwrap_or(0);
    assert_eq!(
        created_a + created_b,
        1,
        "exactly one scan creates the note:\nA {}\nB {}",
        format_output(&out_a),
        format_output(&out_b)
    );
}

#[test]
fn two_scans_late_audio_moves_once() {
    let temp = TempDir::new("bob-cli-scan-interleave-late-audio");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("lib/chat/listen.pdf"), "Listen");
    assert_success(&run_scan(&env, &[]));
    write_file(&env.vault.join("xlib/chat/listen.mp3"), "late-audio");
    let hs_a = Handshake::new(temp.path(), "a");
    let hs_b = Handshake::new(temp.path(), "b");
    let a =
        spawn_scan(&env, &["-f", "json"], &hs_a, "after_prepare", false, None);
    let b =
        spawn_scan(&env, &["-f", "json"], &hs_b, "after_prepare", false, None);
    wait_pause(&hs_a, 1);
    wait_pause(&hs_b, 1);
    resume(&hs_a, 1);
    let out_a = a.wait();
    resume(&hs_b, 1);
    let out_b = b.wait();
    assert_eq!(out_a.status.code(), Some(0), "{}", format_output(&out_a));
    assert_eq!(out_b.status.code(), Some(0), "{}", format_output(&out_b));
    assert!(env.vault.join("lib/chat/listen.mp3").is_file());
    assert!(!env.vault.join("xlib/chat/listen.mp3").exists());
}

#[test]
fn intake_move_holds_maintenance_lock_until_note_exists() {
    let temp = TempDir::new("bob-cli-scan-interleave-paired-note");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("xlib/chat/pair.pdf"), "Pair");
    let hs = Handshake::new(temp.path(), "hs");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "after_intake_move",
        false,
        None,
    );
    wait_pause(&hs, 1);
    assert!(
        env.vault.join("lib/chat/pair.pdf").is_file(),
        "PDF has moved"
    );
    assert!(
        !env.vault.join("ref/chat/pair.md").exists(),
        "note is not filed yet"
    );
    assert!(
        try_lock_exclusive(&env.lock).is_err(),
        "vault-sync-like taker cannot enter until the paired note exists"
    );
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    assert!(env.vault.join("ref/chat/pair.md").is_file());
}

// --- 6. overwrite recovery before hook; intent during prepare ---

#[test]
fn recovery_runs_under_locks_before_hook() {
    let (temp, vault, state) =
        overwrite_recovery::fixture("bob-cli-scan-interleave-recovery-hook");
    let base = overwrite_recovery::head(&vault);
    fs::write(
        vault.join("ref/blogs/half-written.md"),
        "---\nid: half-written\n---\nCRASHED\n",
    )
    .expect("dirty note");
    overwrite_recovery::write_intent(
        &state,
        &vault,
        &base,
        None,
        &["ref/blogs/half-written.md"],
        &[],
    );
    let hook_log = temp.path().join("hook.log");
    let script = temp.path().join("pre-scan");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\n\
             if grep -q CRASHED ref/blogs/half-written.md; then printf TOO_EARLY >> {log}; fi\n\
             printf HOOK >> {log}\n",
            log = shell_single_quote(path_str(&hook_log))
        ),
    );
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        &format!(
            "highlights:\n  pre_scan_hook: {}\n",
            shell_single_quote(path_str(&script))
        ),
    );
    let lock = temp.path().join("bob_sync.lock");
    let output = bob_command()
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .env("BOB_DIR", &vault)
        .env("BOB_CONFIG_FILE", &config)
        .env("XDG_STATE_HOME", &state)
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env("BOB_NOW", SCAN_JSON_NOW)
        .output()
        .expect("scan with pending recovery");
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    assert!(
        stderr(&output)
            .contains("recovered: rolled back an interrupted overwrite"),
        "{}",
        format_output(&output)
    );
    let hook = fs::read_to_string(&hook_log).expect("hook log");
    assert!(
        hook.contains("HOOK") && !hook.contains("TOO_EARLY"),
        "recovery must finish before the hook runs: {hook}"
    );
}

#[test]
fn intent_arriving_during_prepare_invalidates_the_plan() {
    let (temp, vault, state) =
        overwrite_recovery::fixture("bob-cli-scan-interleave-intent-during");
    let base = overwrite_recovery::head(&vault);
    write_marker_pdf(&vault.join("lib/blogs/fresh.pdf"), "Fresh");
    let env = ScanEnv {
        vault: vault.clone(),
        state: state.clone(),
        lock: temp.path().join("bob_sync.lock"),
    };
    let hs = Handshake::new(temp.path(), "hs");
    let child =
        spawn_scan(&env, &["-f", "json"], &hs, "after_prepare", false, None);
    wait_pause(&hs, 1);
    fs::write(
        vault.join("ref/blogs/half-written.md"),
        "---\nid: half-written\n---\nCRASHED\n",
    )
    .expect("crash the note");
    overwrite_recovery::write_intent(
        &state,
        &vault,
        &base,
        None,
        &["ref/blogs/half-written.md"],
        &[],
    );
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(
        output.status.code(),
        Some(0),
        "invalidated plan recovers then continues:\n{}",
        format_output(&output)
    );
    let note = fs::read_to_string(vault.join("ref/blogs/half-written.md"))
        .expect("restored note");
    assert!(
        note.contains("body"),
        "intent arriving during prepare must recover: {note}"
    );
    assert!(
        !overwrite_recovery::intent_path(&state, &vault).exists(),
        "intent is cleared"
    );
    assert!(vault.join("ref/blogs/fresh.md").is_file());
}

// --- 7. human/json/receipt agreement ---

#[test]
fn human_verbose_and_json_no_work_agree_with_chatty_hook() {
    let temp = TempDir::new("bob-cli-scan-interleave-modes");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("lib/chat/stable.pdf"), "Stable");
    assert_success(&run_scan(&env, &[]));
    let receipt_before =
        fs::read(scan_receipt_path(&env.state)).expect("receipt");
    let script = temp.path().join("pre-scan");
    write_executable(
        &script,
        "#!/bin/sh\nprintf 'hook stdout line\\n'\nprintf 'hook stderr line\\n' >&2\n",
    );
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        &format!(
            "highlights:\n  pre_scan_hook: {}\n",
            shell_single_quote(path_str(&script))
        ),
    );
    let _scan = hold_scan_writer_lock(&env.state);
    let _maint = hold_vault_maintenance_lock(&env.lock);

    let json = {
        let mut command = bob_command();
        command.arg("ref").arg("scan").arg("-f").arg("json");
        apply_scan_env(&mut command, &env)
            .env("BOB_CONFIG_FILE", &config)
            .output()
            .expect("json")
    };
    assert_eq!(json.status.code(), Some(0), "{}", format_output(&json));
    assert_no_lock_wait(&json);
    let document = scan_json_stdout(&json);
    assert_eq!(document["ok"], true);
    assert_eq!(document["summary"]["unchanged"], 1);
    assert!(
        !stdout(&json).contains("hook stdout line"),
        "chatty hook must not corrupt JSON stdout:\n{}",
        format_output(&json)
    );
    assert!(
        stderr(&json).contains("hook stdout line")
            && stderr(&json).contains("hook stderr line"),
        "{}",
        format_output(&json)
    );

    let human = {
        let mut command = bob_command();
        command.arg("ref").arg("scan").arg("--verbose");
        apply_scan_env(&mut command, &env)
            .env("BOB_CONFIG_FILE", &config)
            .output()
            .expect("human")
    };
    assert_eq!(human.status.code(), Some(0), "{}", format_output(&human));
    assert_no_lock_wait(&human);
    assert!(
        stdout(&human).contains("notes_unchanged: 1"),
        "{}",
        format_output(&human)
    );
    assert_eq!(
        fs::read(scan_receipt_path(&env.state)).expect("receipt after"),
        receipt_before,
        "no-work modes must not replace the receipt"
    );
}

fn plant_clash_destination(env: &ScanEnv) {
    write_marker_pdf(&env.vault.join("lib/chat/clash.pdf"), "Existing");
}

#[test]
fn prelock_intake_collision_writes_no_receipt() {
    let temp = TempDir::new("bob-cli-scan-interleave-prelock-receipt");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("xlib/chat/clash.pdf"), "Clash");
    let hs = Handshake::new(temp.path(), "hs");
    let child =
        spawn_scan(&env, &["-f", "json"], &hs, "after_prepare", false, None);
    wait_pause(&hs, 1);
    plant_clash_destination(&env);
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        !scan_receipt_path(&env.state).exists(),
        "a destination planted before lock acquisition is prelock:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], false);
    assert_eq!(
        document["error"]["code"],
        "intake_collision",
        "{}",
        format_output(&output)
    );
}

#[test]
fn human_prelock_intake_collision_writes_no_receipt() {
    let temp = TempDir::new("bob-cli-scan-interleave-human-prelock");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("xlib/chat/clash.pdf"), "Clash");
    let hs = Handshake::new(temp.path(), "hs");
    let child = spawn_scan(&env, &[], &hs, "after_prepare", false, None);
    wait_pause(&hs, 1);
    plant_clash_destination(&env);
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        !scan_receipt_path(&env.state).exists(),
        "human prelock collision must not write a receipt:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("xlib intake collision"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn post_lock_intake_collision_writes_error_receipt() {
    let temp = TempDir::new("bob-cli-scan-interleave-postlock-receipt");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("xlib/chat/clash.pdf"), "Clash");
    let hs = Handshake::new(temp.path(), "hs");
    let child =
        spawn_scan(&env, &["-f", "json"], &hs, "before_intake", false, None);
    wait_pause(&hs, 1);
    plant_clash_destination(&env);
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let text = stdout(&output);
    let receipt = fs::read_to_string(scan_receipt_path(&env.state))
        .expect("post-lock hard failure writes a receipt");
    assert_eq!(
        receipt, text,
        "JSON stdout and the post-lock error receipt must match"
    );
    let document: Value = serde_json::from_str(text.trim()).expect("json");
    assert_eq!(document["ok"], false);
    assert_eq!(document["error"]["code"], "intake_collision");
}

#[test]
fn human_post_lock_intake_collision_writes_error_receipt() {
    let temp = TempDir::new("bob-cli-scan-interleave-human-postlock");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("xlib/chat/clash.pdf"), "Clash");
    let hs = Handshake::new(temp.path(), "hs");
    let child = spawn_scan(&env, &[], &hs, "before_intake", false, None);
    wait_pause(&hs, 1);
    plant_clash_destination(&env);
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let receipt: Value = serde_json::from_str(
        &fs::read_to_string(scan_receipt_path(&env.state))
            .expect("human post-lock failure writes a receipt"),
    )
    .expect("receipt json");
    assert_eq!(receipt["ok"], false);
    assert_eq!(receipt["error"]["code"], "intake_collision");
    assert!(
        stderr(&output).contains("xlib intake collision"),
        "{}",
        format_output(&output)
    );
}

// --- Landing repairs: coherent evidence, combined collisions, receipts ---

#[test]
fn unrelated_daily_edit_finalizes_without_reparsing_pdfs() {
    let temp = TempDir::new("bob-cli-scan-interleave-finalization-only");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let first = env.vault.join("lib/chat/first.pdf");
    write_textbundle(
        &first,
        "First",
        b"first-asset",
        "text.md",
        Some("#task New follow up"),
    );
    write_marker_pdf(&env.vault.join("lib/chat/second.pdf"), "Second");
    let daily = env.vault.join("2026/day.md");
    write_file(&daily, "before\n");

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_evidence",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    fs::write(&daily, "after!\n\n- [ ] #task New follow up\n")
        .expect("edit existing daily note with a matching task");
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let document = scan_json_stdout(&output);
    assert_eq!(document["summary"]["created"], 2);
    let first_note = fs::read_to_string(env.vault.join("ref/chat/first.md"))
        .expect("first ref note");
    assert!(
        !first_note
            .lines()
            .any(|line| line.starts_with("- [ ] #task New follow up")),
        "shared finalization must see the new daily task and skip its duplicate:\n{first_note}"
    );
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        1,
        "finalization-only refresh parses no PDFs: {plan_log}"
    );
    assert!(
        lines[0].starts_with("locked=0 count=2 "),
        "only the initial full pass should plan PDFs:\n{plan_log}"
    );
}

#[test]
fn sidecar_edit_replans_only_its_pdf() {
    let temp = TempDir::new("bob-cli-scan-interleave-subset-refresh");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let first = env.vault.join("lib/chat/first.pdf");
    let second = env.vault.join("lib/chat/second.pdf");
    write_textbundle(
        &first,
        "First",
        b"first-asset",
        "text.md",
        Some("Old first"),
    );
    write_textbundle(
        &second,
        "Second",
        b"second-asset",
        "text.md",
        Some("Stable second"),
    );
    assert_success(&run_scan(&env, &[]));

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_evidence",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    let sidecar = first.with_extension("textbundle").join("text.md");
    let body = fs::read_to_string(&sidecar).expect("first sidecar");
    fs::write(
        &sidecar,
        same_length_replace(&body, "Old first", "New first"),
    )
    .expect("edit first sidecar");
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let note = env.vault.join("ref/chat/first.md");
    assert!(
        fs::read_to_string(&note)
            .expect("first ref note")
            .contains("New first"),
        "subset refresh must import the latest sidecar text"
    );
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        2,
        "one initial and one subset plan: {plan_log}"
    );
    assert!(lines[0].starts_with("locked=0 count=2 "), "{plan_log}");
    assert_eq!(
        lines[1],
        format!("locked=0 count=1 {}", first.display()),
        "only the changed PDF is reparsed outside the locks"
    );
    assert!(!fs::read_to_string(env.vault.join("ref/chat/second.md"))
        .expect("second ref note")
        .contains("New first"));
}

#[test]
fn refresh_that_acquires_vault_link_dependency_replans_its_pdf() {
    // The first plan has no section declaration and does not consult vault
    // links. Its replacement absorbs a published sticky note, which makes
    // the link lookup a live dependency. A daily-note link added after that
    // lookup must select the replacement PDF again and leave a redirect.
    let temp = TempDir::new("bob-cli-scan-interleave-link-acquisition");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let first = env.vault.join("lib/chat/first.pdf");
    let second = env.vault.join("lib/chat/second.pdf");
    write_marker_pdf(&first, "First");
    write_file(
        &first.with_extension("md"),
        "#### [Page 1](highlights://first#page=1)\n\nA keeper\n",
    );
    write_marker_pdf(&second, "Second");
    let daily = env.vault.join("2026/day.md");
    write_file(&daily, "No reference links yet.\n");
    assert_success(&run_scan(&env, &[]));

    let first_note = env.vault.join("ref/chat/first.md");
    let published = fs::read_to_string(&first_note).expect("published note");
    // Seed the real sync fixture with the published sticky-note shape used
    // by the renderer's reversible-declaration regression.
    let old_id = "h-oldabc123";
    let frontmatter = published
        .split_once("\n---\n")
        .expect("reference frontmatter")
        .0;
    write_file(
        &first_note,
        &format!(
            "{frontmatter}\n---\n\n# First\n\n![[obsidian#^ref-first]]\n\n## Highlights\n\n<!-- highlights:begin -->\n\n### Page 1\n\n> [!note] A keeper\n\n^{old_id}\n\n<!-- highlights:end -->\n"
        ),
    );

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let mut child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_evidence,before_refresh,before_refresh_evidence",
        true,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    write_file(
        &first.with_extension("md"),
        "#### [Page 1](highlights://first#page=1)\n\n# Memory\n\nA keeper\n",
    );
    resume(&hs, 1);

    let stage = child.wait_pause(&hs, 2);
    assert!(stage.ends_with(":before_refresh"), "{stage}");
    resume(&hs, 2);

    let stage = child.wait_pause(&hs, 3);
    assert!(stage.ends_with(":before_refresh_evidence"), "{stage}");
    write_file(
        &daily,
        &format!("See [[ref/chat/first#^{old_id}|the old block]].\n"),
    );
    resume(&hs, 3);

    let stage = child.wait_pause(&hs, 4);
    assert!(stage.ends_with(":before_refresh"), "{stage}");
    resume(&hs, 4);
    let stage = child.wait_pause(&hs, 5);
    assert!(stage.ends_with(":before_refresh_evidence"), "{stage}");
    resume(&hs, 5);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let updated = fs::read_to_string(&first_note).expect("updated note");
    assert!(updated.contains("[!info] Section declaration"), "{updated}");
    assert!(
        updated.contains("Now the card of [[#^s-memory|Memory]]"),
        "the old block must redirect to the declared section:\n{updated}"
    );
    assert!(updated.contains(&format!("^{old_id}")), "{updated}");

    let lines = fs::read_to_string(&plan_log)
        .expect("plan log")
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 3, "initial and two targeted passes: {lines:?}");
    assert!(lines[0].starts_with("locked=0 count=2 "), "{lines:?}");
    assert_eq!(lines[1], format!("locked=0 count=1 {}", first.display()));
    assert_eq!(lines[2], format!("locked=0 count=1 {}", first.display()));
}

#[test]
fn root_parent_refresh_selects_owner_and_resolver_consumer_only() {
    // The owner PDF has a pending reading-task line edit in obsidian.md. A
    // new PDF resolves the `ob` alias to that root note. Moving the alias
    // after planning must refresh both plans, and the replacement birth
    // must use the new canonical route. The settled control PDF has no such
    // dependency and stays out of the subset.
    let temp = TempDir::new("bob-cli-scan-interleave-parent-resolver");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    let obsidian = env.vault.join("obsidian.md");
    write_file(
        &obsidian,
        "---\ntype: \"[[area]]\"\nproject_name_aliases: [\"ob\"]\n---\n\n# Obsidian\n",
    );
    let newroot = env.vault.join("newroot.md");
    write_area_note(&newroot, "New Root");
    let owner = env.vault.join("lib/chat/owner.pdf");
    let control = env.vault.join("lib/chat/control.pdf");
    write_highlights_pdf(
        &owner,
        "- status: ready\n- parent: obsidian\n- title: Owner\n",
    );
    write_marker_pdf(&control, "Control");
    let control_note = env.vault.join("ref/chat/control.md");
    seed_v1_ref_note(
        &control_note,
        "- [/] #task #ref [[lib/chat/control.pdf]] #hide ^ref",
    );
    assert_success(&run_scan(&env, &[]));

    let root_before = fs::read_to_string(&obsidian).expect("obsidian");
    let control_note_before =
        fs::read_to_string(&control_note).expect("control note");
    let owner_task = root_before
        .lines()
        .find(|line| line.contains("[[ref/chat/owner|"))
        .expect("owner task");
    assert!(owner_task.starts_with("- [ ]"), "{owner_task}");
    let owner_note = env.vault.join("ref/chat/owner.md");
    let owner_note_before =
        fs::read_to_string(&owner_note).expect("owner note");
    assert!(
        owner_note_before.contains("status: ready"),
        "{owner_note_before}"
    );
    fs::write(
        &owner_note,
        owner_note_before.replace("status: ready", "status: wip"),
    )
    .expect("make owner status drive a parent task update");

    let consumer = env.vault.join("lib/chat/consumer.pdf");
    write_highlights_pdf(
        &consumer,
        "- status: wip\n- parent: ob\n- title: Consumer\n",
    );
    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json", "--write-pdfs"],
        &hs,
        "before_evidence",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    let old_root = fs::read_to_string(&obsidian).expect("old root");
    let new_root = fs::read_to_string(&newroot).expect("new root");
    fs::write(
        &obsidian,
        old_root.replace("project_name_aliases: [\"ob\"]\n", ""),
    )
    .expect("remove old alias");
    fs::write(
        &newroot,
        new_root.replace(
            "type: \"[[area]]\"\n",
            "type: \"[[area]]\"\nproject_name_aliases: [\"ob\"]\n",
        ),
    )
    .expect("add alias to new root");
    resume(&hs, 1);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let consumer_note =
        fs::read_to_string(env.vault.join("ref/chat/consumer.md"))
            .expect("consumer note");
    assert!(
        consumer_note.contains("parent: \"[[newroot]]\""),
        "birth must use the current alias target:\n{consumer_note}"
    );
    assert!(
        consumer_note.contains("![[newroot#^ref-consumer]]"),
        "managed embed must use the current route:\n{consumer_note}"
    );
    let root_after = fs::read_to_string(&obsidian).expect("root after");
    assert!(
        root_after.contains(&owner_task.replacen("- [ ]", "- [/]", 1)),
        "the owner write must replan against current root bytes:\n{root_after}"
    );
    assert_eq!(
        fs::read_to_string(&control_note).expect("control note after"),
        control_note_before,
        "the control PDF stays outside the parent refresh subset"
    );

    let lines = fs::read_to_string(&plan_log)
        .expect("plan log")
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 2, "one targeted parent refresh: {lines:?}");
    assert!(lines[0].starts_with("locked=0 count=3 "), "{lines:?}");
    assert_eq!(
        lines[1],
        format!("locked=0 count=2 {} {}", consumer.display(), owner.display()),
        "the parent consumer and the root write owner refresh; control stays retained"
    );
}

fn routed_task_sidecar(route: &str) -> String {
    format!(
        "#### [Page 1](highlights://routed#page=1)\n\n> A routed annotation.\n\n- #task Carry this follow-up @{route}\n"
    )
}

#[test]
fn refresh_replacement_drops_former_routed_note_owner() {
    // An existing reference plan changes its routed task target. Once the
    // replacement is adopted, editing only the former target at the lock
    // boundary must not select the PDF again.
    let temp = TempDir::new("bob-cli-scan-interleave-owner-replacement");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let former = env.vault.join("former.md");
    let newer = env.vault.join("newer.md");
    write_area_note(&former, "Former");
    write_area_note(&newer, "Newer");
    let pdf = env.vault.join("lib/chat/routed.pdf");
    write_marker_pdf(&pdf, "Routed");
    write_file(
        &pdf.with_extension("md"),
        "#### [Page 1](highlights://routed#page=1)\n\n> A routed annotation.\n",
    );
    assert_success(&run_scan(&env, &[]));
    write_file(&pdf.with_extension("md"), &routed_task_sidecar("former"));

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_evidence,before_lock",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    write_file(&pdf.with_extension("md"), &routed_task_sidecar("newer"));
    resume(&hs, 1);

    let stage = wait_pause(&hs, 2);
    assert!(stage.ends_with(":before_lock"), "{stage}");
    let former_before = fs::read_to_string(&former).expect("former route");
    fs::write(
        &former,
        format!("{former_before}\nLocal former-note edit.\n"),
    )
    .expect("edit former route after replacement adoption");
    resume(&hs, 2);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let former_after = fs::read_to_string(&former).expect("former after");
    let newer_after = fs::read_to_string(&newer).expect("newer after");
    assert!(
        former_after.contains("Local former-note edit."),
        "{former_after}"
    );
    assert!(
        !former_after.contains("Carry this follow-up"),
        "{former_after}"
    );
    assert!(
        newer_after.contains("Carry this follow-up"),
        "{newer_after}"
    );

    let lines = fs::read_to_string(&plan_log)
        .expect("plan log")
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        2,
        "the former owner must not cause another PDF parse: {lines:?}"
    );
    assert!(lines
        .iter()
        .all(|line| line == &format!("locked=0 count=1 {}", pdf.display())));
}

#[test]
fn current_routed_target_edit_replans_and_preserves_note_content() {
    // The replacement's current target remains a real owner. A target edit
    // after planning must replan its PDF and preserve that concurrent text
    // when the routed task is finally inserted.
    let temp = TempDir::new("bob-cli-scan-interleave-current-owner");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let newer = env.vault.join("newer.md");
    write_area_note(&newer, "Newer");
    let pdf = env.vault.join("lib/chat/current.pdf");
    write_marker_pdf(&pdf, "Current");
    write_file(
        &pdf.with_extension("md"),
        "#### [Page 1](highlights://current#page=1)\n\n> A routed annotation.\n",
    );
    assert_success(&run_scan(&env, &[]));
    write_file(&pdf.with_extension("md"), &routed_task_sidecar("newer"));

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_lock",
        false,
        Some(&plan_log),
    );
    let stage = wait_pause(&hs, 1);
    assert!(stage.ends_with(":before_lock"), "{stage}");
    let current_before = fs::read_to_string(&newer).expect("new route");
    fs::write(
        &newer,
        format!("{current_before}\nConcurrent new-note text.\n"),
    )
    .expect("edit current target after planning");
    resume(&hs, 1);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let current_after = fs::read_to_string(&newer).expect("new route after");
    assert!(
        current_after.contains("Concurrent new-note text."),
        "{current_after}"
    );
    assert!(
        current_after.contains("Carry this follow-up"),
        "{current_after}"
    );
    let lines = fs::read_to_string(&plan_log)
        .expect("plan log")
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        2,
        "current target must trigger one PDF refresh: {lines:?}"
    );
    assert!(lines
        .iter()
        .all(|line| line == &format!("locked=0 count=1 {}", pdf.display())));
}

#[test]
fn moved_reading_locator_replans_only_its_pdf() {
    // The reading-task locator follows its line within existing Markdown.
    // Moving just one PDF's task and changing its mark must select that PDF,
    // then edit the current line while retaining the unrelated task.
    let temp = TempDir::new("bob-cli-scan-interleave-locator-move");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    let parent = env.vault.join("obsidian.md");
    write_area_note(&parent, "Obsidian");
    let target = env.vault.join("lib/chat/target.pdf");
    let control = env.vault.join("lib/chat/control.pdf");
    write_highlights_pdf(
        &target,
        "- status: ready\n- parent: obsidian\n- title: Target\n",
    );
    write_marker_pdf(&control, "Control");
    assert_success(&run_scan(&env, &[]));
    let target_note = env.vault.join("ref/chat/target.md");
    let target_note_before =
        fs::read_to_string(&target_note).expect("target note");
    assert!(
        target_note_before.contains("status: ready"),
        "{target_note_before}"
    );
    fs::write(
        &target_note,
        target_note_before.replace("status: ready", "status: wip"),
    )
    .expect("make the located task require a current-line status edit");

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json", "--write-pdfs"],
        &hs,
        "before_evidence",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    let before = fs::read_to_string(&parent).expect("parent before");
    let target_line = before
        .lines()
        .find(|line| line.contains("[[ref/chat/target|"))
        .expect("target reading task");
    let control_line = before
        .lines()
        .find(|line| line.contains("[[ref/chat/control|"))
        .expect("control reading task")
        .to_string();
    assert!(target_line.starts_with("- [ ]"), "{target_line}");
    let mut edited = String::new();
    for line in before.lines() {
        if line == target_line {
            edited.push_str(
                "A note before the moved task.\nAnother inserted line.\n",
            );
            edited.push_str(target_line);
        } else {
            edited.push_str(line);
        }
        edited.push('\n');
    }
    fs::write(&parent, edited)
        .expect("move the target task and change its mark");
    resume(&hs, 1);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let after = fs::read_to_string(&parent).expect("parent after");
    let target_after = after
        .lines()
        .find(|line| line.contains("[[ref/chat/target|"))
        .expect("target task after refresh");
    assert!(
        target_after.starts_with("- [/]"),
        "current task line was not updated:\n{after}"
    );
    assert!(after.contains("A note before the moved task."), "{after}");
    assert!(
        after.contains(&control_line),
        "control task changed:\n{after}"
    );

    let lines = fs::read_to_string(&plan_log)
        .expect("plan log")
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 2, "one PDF's locator refresh: {lines:?}");
    assert!(lines[0].starts_with("locked=0 count=2 "), "{lines:?}");
    assert_eq!(lines[1], format!("locked=0 count=1 {}", target.display()));
}

#[test]
fn archive_id_occupancy_refreshes_preview_without_reparsing() {
    // A stable archive note gains the default preview ID while planning.
    // Finalization must rerun the production reservation path and choose a
    // collision-free ID without parsing the PDF again.
    let temp = TempDir::new("bob-cli-scan-interleave-archive-occupancy");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    let parent = env.vault.join("obsidian.md");
    write_file(
        &parent,
        "---\ntype: \"[[area]]\"\ndone_tasks: \"[[done/obsidian_done]]\"\n---\n\n# Obsidian\n",
    );
    let archive = env.vault.join("done/obsidian_done.md");
    write_file(&archive, "---\nparent: \"[[obsidian]]\"\n---\n\n# Done\n");
    let pdf = env.vault.join("lib/archive.pdf");
    write_highlights_pdf(
        &pdf,
        "- status: wip\n- parent: obsidian\n- title: Archive\n",
    );

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_evidence",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    let archive_before = fs::read_to_string(&archive).expect("archive before");
    fs::write(
        &archive,
        format!("{archive_before}- [x] #task Historical ^ref-archive\n"),
    )
    .expect("occupy initial preview ID");
    resume(&hs, 1);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let archive_after = fs::read_to_string(&archive).expect("archive after");
    let parent_after = fs::read_to_string(&parent).expect("parent after");
    let note = fs::read_to_string(env.vault.join("ref/archive.md"))
        .expect("reference note");
    assert!(archive_after.contains("^ref-archive\n"), "{archive_after}");
    assert!(parent_after.contains("^ref-archive-2"), "{parent_after}");
    assert!(note.contains("![[obsidian#^ref-archive-2]]"), "{note}");

    let lines = fs::read_to_string(&plan_log)
        .expect("plan log")
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    assert_eq!(
        lines,
        vec![format!("locked=0 count=1 {}", pdf.display())],
        "archive occupancy refreshes shared finalization only"
    );
}

#[test]
fn second_edit_before_refresh_joins_the_selected_subset() {
    let temp = TempDir::new("bob-cli-scan-interleave-refresh-union");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let first = env.vault.join("lib/chat/first.pdf");
    let second = env.vault.join("lib/chat/second.pdf");
    write_textbundle(
        &first,
        "First",
        b"first-asset",
        "text.md",
        Some("Old first"),
    );
    write_textbundle(
        &second,
        "Second",
        b"second-asset",
        "text.md",
        Some("Old second"),
    );
    assert_success(&run_scan(&env, &[]));

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_evidence,before_refresh",
        true,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    let first_sidecar = first.with_extension("textbundle").join("text.md");
    let first_body = fs::read_to_string(&first_sidecar).expect("first sidecar");
    fs::write(
        &first_sidecar,
        same_length_replace(&first_body, "Old first", "New first"),
    )
    .expect("edit first sidecar after planning");
    resume(&hs, 1);

    wait_pause(&hs, 2);
    let second_sidecar = second.with_extension("textbundle").join("text.md");
    let second_body =
        fs::read_to_string(&second_sidecar).expect("second sidecar");
    fs::write(
        &second_sidecar,
        same_length_replace(&second_body, "Old second", "New second"),
    )
    .expect("edit second sidecar before refresh snapshot");
    resume(&hs, 2);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    for (path, expected) in [
        (env.vault.join("ref/chat/first.md"), "New first"),
        (env.vault.join("ref/chat/second.md"), "New second"),
    ] {
        assert!(
            fs::read_to_string(path)
                .expect("ref note")
                .contains(expected),
            "refresh must include edits observed after initial stale detection"
        );
    }
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        2,
        "one initial and one combined subset plan: {plan_log}"
    );
    assert!(lines[0].starts_with("locked=0 count=2 "), "{plan_log}");
    assert!(lines[1].starts_with("locked=0 count=2 "), "{plan_log}");
    assert!(
        lines.iter().all(|line| line.starts_with("locked=0")),
        "every planning pass stays outside writer locks:\n{plan_log}"
    );
}

#[test]
fn failed_subset_plan_is_replaced_by_later_recovery_without_stale_drafts() {
    let temp = TempDir::new("bob-cli-scan-interleave-refresh-recovery");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/recover.pdf");
    write_textbundle(
        &pdf,
        "Recover",
        b"recover-asset",
        "text.md",
        Some("#task Old follow up"),
    );
    let original_pdf = fs::read(&pdf).expect("original PDF");
    let sidecar = pdf.with_extension("textbundle").join("text.md");

    let hs = Handshake::new(temp.path(), "hs");
    let mut child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "before_evidence,before_refresh,before_refresh_evidence",
        true,
        None,
    );
    wait_pause(&hs, 1);
    let body = fs::read_to_string(&sidecar).expect("sidecar");
    fs::write(
        &sidecar,
        same_length_replace(&body, "Old follow up", "New follow up"),
    )
    .expect("edit task candidate");
    resume(&hs, 1);

    wait_pause(&hs, 2);
    fs::write(&pdf, b"not a PDF").expect("make subset plan fail");
    resume(&hs, 2);

    wait_pause(&hs, 3);
    fs::write(&pdf, &original_pdf).expect("restore PDF before evidence");
    resume(&hs, 3);

    child.wait_pause(&hs, 4);
    resume(&hs, 4);
    child.wait_pause(&hs, 5);
    resume(&hs, 5);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let note = env.vault.join("ref/chat/recover.md");
    let note = fs::read_to_string(&note).expect("recovered ref note");
    assert!(note.contains("#task New follow up"), "{note}");
    assert!(
        !note.contains("#task Old follow up"),
        "the abandoned draft's candidate must not survive the Failed outcome:\n{note}"
    );
}

#[test]
fn preparation_churn_uses_four_subset_passes_and_one_rebuild() {
    let temp = TempDir::new("bob-cli-scan-interleave-preparation-budget");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/churn.pdf");
    write_textbundle(&pdf, "Churn", b"churn-asset", "text.md", Some("Old"));
    let sidecar = pdf.with_extension("textbundle").join("text.md");
    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "planning,before_evidence,before_refresh",
        true,
        Some(&plan_log),
    );

    wait_pause(&hs, 1);
    resume(&hs, 1);
    wait_pause(&hs, 2);
    let body = fs::read_to_string(&sidecar).expect("sidecar");
    fs::write(&sidecar, same_length_replace(&body, "Old", "New"))
        .expect("initial sidecar edit");
    resume(&hs, 2);

    let mut seq = 3;
    let mut current = "New";
    for pass in 0..4 {
        wait_pause(&hs, seq);
        assert!(
            fs::read_to_string(&hs.ready)
                .expect("ready stage")
                .ends_with(":before_refresh"),
            "refresh pass {pass} should pause before its fresh snapshot"
        );
        resume(&hs, seq);
        seq += 1;

        wait_pause(&hs, seq);
        assert!(
            fs::read_to_string(&hs.ready)
                .expect("ready stage")
                .ends_with(":planning"),
            "refresh pass {pass} should pause before subset planning"
        );
        let next = if current == "New" { "Old" } else { "New" };
        let body = fs::read_to_string(&sidecar).expect("sidecar");
        fs::write(&sidecar, same_length_replace(&body, current, next))
            .expect("churn sidecar during refresh planning");
        current = next;
        resume(&hs, seq);
        seq += 1;
    }

    // The sixth planning call is the one permitted full rebuild. Its
    // initial pre-evidence seam also pauses because this test repeats every
    // requested stage; neither pause changes the final input.
    wait_pause(&hs, seq);
    assert!(
        fs::read_to_string(&hs.ready)
            .expect("ready stage")
            .ends_with(":planning"),
        "the bounded fallback should be one full rebuild"
    );
    resume(&hs, seq);
    seq += 1;
    wait_pause(&hs, seq);
    assert!(fs::read_to_string(&hs.ready)
        .expect("ready stage")
        .ends_with(":before_evidence"));
    resume(&hs, seq);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let note = fs::read_to_string(env.vault.join("ref/chat/churn.md"))
        .expect("churn ref note");
    assert!(
        note.contains(current),
        "latest stable content must win: {note}"
    );
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        6,
        "initial plan + four subset passes + one full rebuild:\n{plan_log}"
    );
    assert!(
        lines
            .iter()
            .all(|line| line.starts_with("locked=0 count=1 ")),
        "all bounded preparation parses stay unlocked:\n{plan_log}"
    );
}

#[test]
fn pdf_created_during_planning_replans_with_both() {
    // A PDF arriving while the `planning` handshake is paused must not be
    // omitted: the pre/post read-set comparison must mark the old plan
    // stale so the bounded retry rebuilds with current data.
    let temp = TempDir::new("bob-cli-scan-interleave-planning-membership");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&env.vault.join("lib/blogs/first.pdf"), "First");
    let hs = Handshake::new(temp.path(), "hs");
    let child = spawn_scan(&env, &["-f", "json"], &hs, "planning", false, None);
    wait_pause(&hs, 1);
    write_marker_pdf(&env.vault.join("lib/blogs/second.pdf"), "Second");
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(
        output.status.code(),
        Some(0),
        "new PDF during planning must replan, not omit:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["summary"]["pdfs"], 2);
    assert_eq!(document["summary"]["created"], 2);
    assert!(env.vault.join("ref/blogs/first.md").is_file());
    assert!(env.vault.join("ref/blogs/second.md").is_file());
}

#[test]
fn same_length_edits_before_evidence_replan() {
    // Same-length sidecar/ref/config/parent edits after reads but before
    // evidence capture must invalidate: content hashes (not mtime/size)
    // plus membership are compared pre vs post inside preparation.
    let temp = TempDir::new("bob-cli-scan-interleave-before-evidence");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/live.pdf");
    write_textbundle_with_asset(&pdf, "Live", b"asset-v1");
    assert_success(&run_scan(&env, &[]));
    let note = env.vault.join("ref/chat/live.md");
    let sidecar = pdf.with_extension("textbundle").join("text.md");
    let sidecar_before = fs::read_to_string(&sidecar).expect("sidecar");
    assert_eq!(sidecar_before.len(), sidecar_before.len());
    // Same-length sidecar edit (change one char, keep length).
    let mut sidecar_chars: Vec<char> = sidecar_before.chars().collect();
    if let Some(first) = sidecar_chars.first_mut() {
        *first = if *first == '>' { '#' } else { '>' };
    }
    let sidecar_edited: String = sidecar_chars.into_iter().collect();
    assert_eq!(sidecar_edited.len(), sidecar_before.len());

    let hs = Handshake::new(temp.path(), "hs");
    let config = temp.path().join("config.yml");
    write_file(&config, "highlights:\n  foo: bar\n");
    let child = {
        let mut command = bob_command();
        command.arg("ref").arg("scan").arg("-f").arg("json");
        apply_scan_env(&mut command, &env)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_REF_SCAN_TEST_PAUSE", "before_evidence")
            .env("BOB_REF_SCAN_TEST_READY", &hs.ready)
            .env("BOB_REF_SCAN_TEST_GO", &hs.go)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        SpawnedScan {
            child: Some(command.spawn().expect("spawn")),
        }
    };
    wait_pause(&hs, 1);
    // Same-length edits after reads, before evidence capture.
    fs::write(&sidecar, &sidecar_edited).expect("edit sidecar same length");
    let note_before = fs::read_to_string(&note).expect("note");
    // Same-length ref-note edit: flip one char, keep length.
    let mut note_chars: Vec<char> = note_before.chars().collect();
    if let Some(c) = note_chars.iter_mut().find(|c| **c == 'L') {
        *c = 'M';
    }
    let note_edited: String = note_chars.into_iter().collect();
    assert_eq!(note_edited.len(), note_before.len());
    fs::write(&note, &note_edited).expect("edit note same length");
    // Same-length config edit.
    fs::write(&config, "highlights:\n  foo: baz\n").expect("edit config");
    // Same-length parent edit (area note title).
    let parent_before =
        fs::read_to_string(env.vault.join("obsidian.md")).expect("parent");
    let parent_edited = parent_before.replacen("Obsidian", "ObsidiaN", 1);
    assert_eq!(parent_edited.len(), parent_before.len());
    fs::write(env.vault.join("obsidian.md"), &parent_edited)
        .expect("edit parent");
    // New unselected input: a fresh PDF the old plan did not select.
    write_marker_pdf(&env.vault.join("lib/chat/added.pdf"), "Added");
    resume(&hs, 1);
    let output = child.wait();
    // Must replan with current data or fail safely; never accept old work
    // with new evidence as stale no-work.
    assert!(
        output.status.code() == Some(0) || output.status.code() == Some(1),
        "same-length edits must replan or refuse:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    if document.get("error").is_some() {
        assert_eq!(document["error"]["code"], "inputs_changed");
        assert!(
            document["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("scan inputs changed"),
            "{}",
            format_output(&output)
        );
    } else {
        let created = document["summary"]["created"].as_u64().unwrap_or(0);
        let updated = document["summary"]["updated"].as_u64().unwrap_or(0);
        let failures = document["summary"]["failures"].as_u64().unwrap_or(0);
        assert!(
            created + updated + failures > 0,
            "edits must not be classified stale no-work:\n{}",
            format_output(&output)
        );
        assert!(
            env.vault.join("ref/chat/added.md").is_file()
                || document["summary"]["pdfs"].as_u64().unwrap_or(0) >= 1,
            "new input must be planned:\n{}",
            format_output(&output)
        );
    }
}

fn run_scan_extra(
    env: &ScanEnv,
    extra: &[&str],
    extra_env: &[(&str, &std::ffi::OsStr)],
) -> std::process::Output {
    let mut command = bob_command();
    command.arg("ref").arg("scan");
    for arg in extra {
        command.arg(arg);
    }
    apply_scan_env(&mut command, env);
    for (key, value) in extra_env {
        command.env(key, value);
    }
    command.output().expect("run ref scan")
}

fn same_length_replace(text: &str, from: &str, to: &str) -> String {
    let edited = text.replacen(from, to, 1);
    assert_eq!(
        edited.len(),
        text.len(),
        "replacement must keep the same length: {from:?} -> {to:?}"
    );
    edited
}

#[test]
fn text_markdown_edit_before_evidence_imports_or_refuses() {
    // Same-length text.markdown comment edit after planning reads and
    // before evidence capture. Uses an absolute lib path outside bob_dir
    // so vault-only Markdown enumeration cannot provide false coverage.
    let temp = TempDir::new("bob-cli-scan-interleave-text-markdown");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    let lib = temp.path().join("external-lib");
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    write_marker_pdf(&lib.join("chat/stable.pdf"), "Stable");
    let pdf = lib.join("chat/live.pdf");
    write_textbundle(
        &pdf,
        "Live",
        b"asset-v1",
        "text.markdown",
        Some("Old content"),
    );
    let lib_env = [("BOB_HIGHLIGHTS_LIB_DIR", lib.as_os_str())];
    assert_success(&run_scan_extra(&env, &[], &lib_env));
    let note = env.vault.join("ref/chat/live.md");
    let stable = env.vault.join("ref/chat/stable.md");
    let before = fs::read_to_string(&note).expect("note");
    let stable_before = fs::read_to_string(&stable).expect("stable note");
    assert!(
        before.contains("Old content"),
        "initial import must include the sidecar comment:\n{before}"
    );
    let sidecar = pdf.with_extension("textbundle").join("text.markdown");
    let output =
        edit_at_pause(&env, temp.path(), "before_evidence", &lib_env, || {
            let body = fs::read_to_string(&sidecar).expect("sidecar");
            fs::write(
                &sidecar,
                same_length_replace(&body, "Old content", "New content"),
            )
            .expect("edit text.markdown");
        });
    assert_inputs_changed_or_imported(&output, &note, &before, "New content");
    assert_eq!(
        fs::read_to_string(&stable).expect("stable after"),
        stable_before,
        "no-work candidate must stay untouched"
    );
}

#[test]
fn text_md_edit_before_evidence_imports_or_refuses() {
    let temp = TempDir::new("bob-cli-scan-interleave-text-md");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    write_marker_pdf(&env.vault.join("lib/chat/stable.pdf"), "Stable");
    let pdf = env.vault.join("lib/chat/live.pdf");
    write_textbundle(&pdf, "Live", b"asset-v1", "text.md", Some("Old content"));
    assert_success(&run_scan(&env, &[]));
    let note = env.vault.join("ref/chat/live.md");
    let before = fs::read_to_string(&note).expect("note");
    let sidecar = pdf.with_extension("textbundle").join("text.md");
    let output =
        edit_at_pause(&env, temp.path(), "before_evidence", &[], || {
            let body = fs::read_to_string(&sidecar).expect("sidecar");
            fs::write(
                &sidecar,
                same_length_replace(&body, "Old content", "New content"),
            )
            .expect("edit text.md");
        });
    assert_inputs_changed_or_imported(&output, &note, &before, "New content");
}

#[test]
fn source_image_edit_before_evidence_copies_or_refuses() {
    let temp = TempDir::new("bob-cli-scan-interleave-source-image");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/live.pdf");
    write_textbundle_with_asset(&pdf, "Live", b"asset-v1");
    assert_success(&run_scan(&env, &[]));
    let note = env.vault.join("ref/chat/live.md");
    let before = fs::read_to_string(&note).expect("note");
    let source = pdf.with_extension("textbundle").join("assets/figure.png");
    let assets = env.vault.join("ref/chat/live.assets");
    let dest_before = first_asset_bytes(&assets);
    let output =
        edit_at_pause(&env, temp.path(), "before_evidence", &[], || {
            fs::write(&source, b"asset-v2").expect("edit source image");
        });
    assert!(
        output.status.code() == Some(0) || output.status.code() == Some(1),
        "{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    if document.get("error").is_some() {
        assert_eq!(document["error"]["code"], "inputs_changed");
        assert!(
            document["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("scan inputs changed"),
            "{}",
            format_output(&output)
        );
        assert_eq!(fs::read_to_string(&note).expect("note"), before);
        assert_eq!(first_asset_bytes(&assets), dest_before);
        assert!(
            !asset_dir_contains(&assets, b"asset-v2"),
            "refusal must not copy the edited source"
        );
    } else {
        assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
        assert!(
            asset_dir_contains(&assets, b"asset-v2"),
            "replan must copy the current source asset:\n{}",
            format_output(&output)
        );
    }
}

#[test]
fn dest_asset_edit_before_evidence_restores_or_refuses() {
    let temp = TempDir::new("bob-cli-scan-interleave-dest-asset");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/live.pdf");
    write_textbundle_with_asset(&pdf, "Live", b"asset-v1");
    assert_success(&run_scan(&env, &[]));
    let note = env.vault.join("ref/chat/live.md");
    let before = fs::read_to_string(&note).expect("note");
    let assets = env.vault.join("ref/chat/live.assets");
    let dest = first_asset_path(&assets);
    let dest_before = fs::read(&dest).expect("dest bytes");
    assert_eq!(dest_before, b"asset-v1");
    let output =
        edit_at_pause(&env, temp.path(), "before_evidence", &[], || {
            fs::write(&dest, b"asset-vX").expect("edit dest asset");
        });
    assert!(
        output.status.code() == Some(0) || output.status.code() == Some(1),
        "{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    let dest_after = fs::read(&dest).expect("dest after");
    if document.get("error").is_some() {
        assert_eq!(document["error"]["code"], "scan_failed");
        assert!(
            document["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("scan inputs changed"),
            "{}",
            format_output(&output)
        );
        assert_eq!(fs::read_to_string(&note).expect("note"), before);
        assert_eq!(dest_after, b"asset-vX");
    } else {
        assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
        assert_eq!(
            dest_after,
            b"asset-v1",
            "replan must restore dest from the unchanged source:\n{}",
            format_output(&output)
        );
    }
}

#[test]
fn pdf_added_after_snapshot_replans_with_both_or_refuses() {
    // Membership at the discovery/snapshot boundary: the planned PDF list
    // is derived from the membership snapshot, so a PDF planted after that
    // snapshot must invalidate instead of being omitted.
    let temp = TempDir::new("bob-cli-scan-interleave-after-snapshot");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    write_marker_pdf(&env.vault.join("lib/chat/stable.pdf"), "Stable");
    assert_success(&run_scan(&env, &[]));
    let stable = env.vault.join("ref/chat/stable.md");
    let stable_before = fs::read_to_string(&stable).expect("stable");
    let added = env.vault.join("lib/chat/added.pdf");
    let added_note = env.vault.join("ref/chat/added.md");
    let output =
        edit_at_pause(&env, temp.path(), "after_snapshot", &[], || {
            write_marker_pdf(&added, "Added");
        });
    assert!(
        output.status.code() == Some(0) || output.status.code() == Some(1),
        "{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    if document.get("error").is_some() {
        assert_eq!(document["error"]["code"], "inputs_changed");
        assert!(
            document["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("scan inputs changed"),
            "{}",
            format_output(&output)
        );
        assert!(!added_note.exists(), "refusal must not create the new note");
        assert_eq!(fs::read_to_string(&stable).expect("stable"), stable_before);
    } else {
        assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
        assert_eq!(document["summary"]["pdfs"], 2);
        assert!(
            added_note.is_file(),
            "replan must include the PDF that arrived at the snapshot boundary:\n{}",
            format_output(&output)
        );
        assert_eq!(
            fs::read_to_string(&stable).expect("stable after"),
            stable_before
        );
    }
}

fn first_asset_path(dir: &Path) -> PathBuf {
    let mut files = fs::read_dir(dir)
        .expect("assets dir")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            entry.file_type().ok()?.is_file().then(|| entry.path())
        })
        .collect::<Vec<_>>();
    files.sort();
    files.into_iter().next().unwrap_or_else(|| {
        panic!("expected an image asset in {}", dir.display())
    })
}

fn first_asset_bytes(dir: &Path) -> Vec<u8> {
    fs::read(first_asset_path(dir)).expect("read dest asset")
}

fn asset_dir_contains(dir: &Path, bytes: &[u8]) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        fs::read(entry.path()).is_ok_and(|contents| contents == bytes)
    })
}

fn entry_names(dir: &Path) -> Vec<String> {
    let mut names = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .map(|entry| {
            entry
                .unwrap_or_else(|error| {
                    panic!("read entry in {}: {error}", dir.display())
                })
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[test]
fn queued_queued_output_collision_rejects_without_publication() {
    // Two queued PDFs mapping to one ref note must be rejected as dry-run
    // does, never overwriting one reference with the other. On a volume
    // that aliases the names, there is only one physical queued input.
    let temp = TempDir::new("bob-cli-scan-interleave-queued-queued");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    let case_sensitive = case_sensitive_filesystem(&env.vault);
    write_marker_pdf(&env.vault.join("xlib/blogs/clash.pdf"), "First");
    write_marker_pdf(&env.vault.join("xlib/blogs/clash.PDF"), "Second");

    if !case_sensitive {
        let queued_dir = env.vault.join("xlib/blogs");
        let mut stored_names = entry_names(&queued_dir)
            .into_iter()
            .filter(|name| name.eq_ignore_ascii_case("clash.pdf"))
            .collect::<Vec<_>>();
        stored_names.sort();
        assert_eq!(stored_names.len(), 1);
        let stored_source = queued_dir.join(&stored_names[0]);
        let source_before = fs::read(&stored_source)
            .expect("read the one physical queued input");

        let dry = run_scan(&env, &["-f", "json", "--dry-run"]);
        assert_success(&dry);
        assert_eq!(scan_json_stdout(&dry)["ok"], true);
        assert_eq!(
            fs::read(&stored_source).expect("queued input after dry-run"),
            source_before,
            "dry-run leaves the actual input untouched"
        );
        assert!(!env.vault.join("lib/blogs/clash.pdf").exists());
        assert!(!env.vault.join("ref/blogs/clash.md").exists());

        let output = run_scan(&env, &["-f", "json"]);
        assert_success(&output);
        assert_eq!(scan_json_stdout(&output)["ok"], true);
        assert_eq!(
            fs::read(env.vault.join("lib/blogs/clash.pdf"))
                .expect("read published PDF"),
            source_before,
            "the one stored input is published intact"
        );
        assert!(env.vault.join("ref/blogs/clash.md").is_file());
        assert!(!stored_source.exists());
        return;
    }

    let dry = run_scan(&env, &["-f", "json", "--dry-run"]);
    assert_eq!(dry.status.code(), Some(1), "{}", format_output(&dry));
    assert_eq!(scan_json_stdout(&dry)["error"]["code"], "output_collision");
    let output = run_scan(&env, &["-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "writing scan must reject the collision:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "output_collision");
    assert_eq!(
        document["error"]["paths"],
        serde_json::json!(["ref/blogs/clash.md"])
    );
    // Never overwrites one reference with the other: no moves, no notes.
    assert!(env.vault.join("xlib/blogs/clash.pdf").is_file());
    assert!(env.vault.join("xlib/blogs/clash.PDF").is_file());
    assert!(!env.vault.join("lib/blogs/clash.pdf").exists());
    assert!(!env.vault.join("lib/blogs/clash.PDF").exists());
    assert!(!env.vault.join("ref/blogs/clash.md").exists());
}

#[test]
fn queued_existing_output_collision_rejects_without_overwrite() {
    // A queued PDF colliding with an existing library PDF's note (different
    // case, same ref note) must be rejected before any move, leaving the
    // existing reference untouched.
    let temp = TempDir::new("bob-cli-scan-interleave-queued-existing");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    let case_sensitive = case_sensitive_filesystem(&env.vault);
    write_marker_pdf(&env.vault.join("lib/blogs/clash.PDF"), "Existing");
    assert_success(&run_scan(&env, &[]));
    let note = env.vault.join("ref/blogs/clash.md");
    assert!(note.is_file());
    let note_before = fs::read(&note).expect("existing note");
    let existing_pdf_before = fs::read(env.vault.join("lib/blogs/clash.PDF"))
        .expect("existing library PDF");
    let receipt_before =
        fs::read(scan_receipt_path(&env.state)).expect("receipt");
    write_marker_pdf(&env.vault.join("xlib/blogs/clash.pdf"), "Queued");
    let queued_pdf_before =
        fs::read(env.vault.join("xlib/blogs/clash.pdf")).expect("queued PDF");
    let output = run_scan(&env, &["-f", "json"]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "queued/existing collision must fail:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    let code = document["error"]["code"]
        .as_str()
        .expect("collision error code");
    if case_sensitive {
        assert_eq!(code, "output_collision");
    } else {
        assert!(
            ["output_collision", "intake_collision"].contains(&code),
            "case-insensitive refusal still names a collision: {}",
            format_output(&output)
        );
    }
    assert_eq!(fs::read(&note).expect("note after"), note_before);
    assert_eq!(
        fs::read(env.vault.join("lib/blogs/clash.PDF"))
            .expect("library PDF after"),
        existing_pdf_before,
        "existing library bytes are preserved"
    );
    assert_eq!(
        fs::read(env.vault.join("xlib/blogs/clash.pdf"))
            .expect("queued PDF after"),
        queued_pdf_before,
        "queued PDF is left in place"
    );
    assert_eq!(
        entry_names(&env.vault.join("lib/blogs"))
            .into_iter()
            .filter(|name| name.eq_ignore_ascii_case("clash.PDF"))
            .count(),
        1,
        "there is one stored library input"
    );
    assert_eq!(
        fs::read(scan_receipt_path(&env.state)).expect("receipt after"),
        receipt_before,
        "prelock collision must leave the receipt untouched"
    );
}

#[test]
fn recovery_then_no_work_publishes_receipt() {
    // Recovery inside the mutation window must settle its receipt while
    // serialized: after recovery, a no-work rebuild must not leave the
    // sentinel receipt untouched.
    let (temp, vault, state) =
        overwrite_recovery::fixture("bob-cli-scan-interleave-recovery-nowork");
    let env = ScanEnv {
        vault: vault.clone(),
        state: state.clone(),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_marker_pdf(&vault.join("lib/blogs/stable.pdf"), "Stable");
    let scan_env = ScanEnv {
        vault: vault.clone(),
        state: state.clone(),
        lock: temp.path().join("bob_sync.lock"),
    };
    assert_success(&run_scan(&scan_env, &[]));
    let receipt_before =
        fs::read(scan_receipt_path(&state)).expect("initial receipt");
    // Queue work so preparation sees mutation, then remove it during the
    // pause while planting a valid overwrite intent. Recovery will mutate
    // (publishing a receipt) while the rebuild finds no-work.
    write_marker_pdf(&vault.join("xlib/blogs/queued.pdf"), "Queued");
    let base = overwrite_recovery::head(&vault);
    let hs = Handshake::new(temp.path(), "hs");
    let child =
        spawn_scan(&env, &["-f", "json"], &hs, "after_prepare", false, None);
    wait_pause(&hs, 1);
    fs::remove_file(vault.join("xlib/blogs/queued.pdf")).expect("remove work");
    fs::write(
        vault.join("ref/blogs/half-written.md"),
        "---\nid: half-written\n---\nCRASHED\n",
    )
    .expect("crash note");
    overwrite_recovery::write_intent(
        &state,
        &vault,
        &base,
        None,
        &["ref/blogs/half-written.md"],
        &[],
    );
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(
        output.status.code(),
        Some(0),
        "recovery then no-work must succeed:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], true);
    let receipt_after =
        fs::read(scan_receipt_path(&state)).expect("receipt after recovery");
    assert_ne!(
        receipt_after, receipt_before,
        "recovery must replace the sentinel receipt before no-work return"
    );
    assert!(
        !overwrite_recovery::intent_path(&state, &vault).exists(),
        "intent is cleared"
    );
}

#[test]
fn post_recovery_replan_failure_keeps_direct_output() {
    // When recovery succeeds but the rebuild fails (e.g., a collision
    // planted during the pause), direct output must report the replan
    // failure while the receipt stays as the serialized recovery result.
    let (temp, vault, state) =
        overwrite_recovery::fixture("bob-cli-scan-interleave-recovery-fail");
    let env = ScanEnv {
        vault: vault.clone(),
        state: state.clone(),
        lock: temp.path().join("bob_sync.lock"),
    };
    let case_sensitive = case_sensitive_filesystem(&vault);
    write_marker_pdf(&vault.join("lib/blogs/stable.pdf"), "Stable");
    write_marker_pdf(&vault.join("lib/blogs/clash.PDF"), "Existing");
    let scan_env = ScanEnv {
        vault: vault.clone(),
        state: state.clone(),
        lock: temp.path().join("bob_sync.lock"),
    };
    assert_success(&run_scan(&scan_env, &[]));
    let clash_note = vault.join("ref/blogs/clash.md");
    let clash_note_before = fs::read(&clash_note).expect("filed clash note");
    let library_clash_before = fs::read(vault.join("lib/blogs/clash.PDF"))
        .expect("existing library clash PDF");
    write_marker_pdf(&vault.join("xlib/blogs/queued.pdf"), "Queued");
    let base = overwrite_recovery::head(&vault);
    let hs = Handshake::new(temp.path(), "hs");
    let child =
        spawn_scan(&env, &["-f", "json"], &hs, "after_prepare", false, None);
    wait_pause(&hs, 1);
    fs::write(
        vault.join("ref/blogs/half-written.md"),
        "---\nid: half-written\n---\nCRASHED\n",
    )
    .expect("crash note");
    overwrite_recovery::write_intent(
        &state,
        &vault,
        &base,
        None,
        &["ref/blogs/half-written.md"],
        &[],
    );
    // Plant a queued input for an already-filed library item. The separate
    // folders make this collision real on case-sensitive and case-insensitive
    // volumes alike.
    write_marker_pdf(&vault.join("xlib/blogs/clash.pdf"), "Queued clash");
    let queued_clash_before =
        fs::read(vault.join("xlib/blogs/clash.pdf")).expect("queued clash PDF");
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(
        output.status.code(),
        Some(1),
        "post-recovery replan failure:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["ok"], false);
    let code = document["error"]["code"]
        .as_str()
        .expect("replan collision error code");
    if case_sensitive {
        assert_eq!(code, "output_collision");
    } else {
        assert!(
            ["output_collision", "intake_collision"].contains(&code),
            "case-insensitive replan still refuses the collision: {}",
            format_output(&output)
        );
    }
    assert_eq!(
        fs::read(&clash_note).expect("clash note after replan"),
        clash_note_before,
        "replan leaves the existing reference note untouched"
    );
    assert_eq!(
        fs::read(vault.join("lib/blogs/clash.PDF"))
            .expect("library clash after replan"),
        library_clash_before,
        "replan leaves the filed library input untouched"
    );
    assert_eq!(
        fs::read(vault.join("xlib/blogs/clash.pdf"))
            .expect("queued clash after replan"),
        queued_clash_before,
        "replan leaves the conflicting queued input untouched"
    );
    // Receipt must be the serialized recovery result, not a later unlocked
    // write and not the stale sentinel: it exists and parses, and the
    // intent is cleared by the serialized recovery.
    let receipt = fs::read_to_string(scan_receipt_path(&state))
        .expect("recovery receipt survives replan failure");
    let receipt_doc: Value =
        serde_json::from_str(&receipt).expect("receipt json");
    assert_eq!(receipt_doc["ok"], true);
    assert!(
        !overwrite_recovery::intent_path(&state, &vault).exists(),
        "intent is cleared by serialized recovery"
    );
}

#[test]
fn lock_window_failed_recovery_needs_second_refresh() {
    // Sole-PDF lock-window Failed-to-recovered convergence: a sidecar edit at
    // `after_prepare` selects the PDF, corruption at `before_refresh` makes
    // the subset plan fail, and restoration at `before_refresh_evidence`
    // requires a second subset pass. The old lock branch discarded the
    // returned change and reported no-work; the converged loop imports the
    // current sidecar without an abandoned draft and never plans under locks.
    let temp = TempDir::new("bob-cli-scan-interleave-lock-failed-recovery");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/recover.pdf");
    write_textbundle(
        &pdf,
        "Recover",
        b"recover-asset",
        "text.md",
        Some("#task Old follow up"),
    );
    let original_pdf = fs::read(&pdf).expect("original PDF");
    let sidecar = pdf.with_extension("textbundle").join("text.md");

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "after_prepare,before_refresh,before_refresh_evidence",
        true,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    let body = fs::read_to_string(&sidecar).expect("sidecar");
    fs::write(
        &sidecar,
        same_length_replace(&body, "Old follow up", "New follow up"),
    )
    .expect("edit sidecar between prepare and lock");
    resume(&hs, 1);

    wait_pause(&hs, 2);
    fs::write(&pdf, b"not a PDF").expect("corrupt PDF before refresh");
    resume(&hs, 2);

    wait_pause(&hs, 3);
    fs::write(&pdf, &original_pdf).expect("restore PDF before evidence");
    resume(&hs, 3);

    // The converged loop needs one more subset pass that observes the Failed
    // outcome and recovers it. Drain the remaining pauses without further
    // edits so the second pass sees stable bytes.
    wait_pause(&hs, 4);
    resume(&hs, 4);
    wait_pause(&hs, 5);
    resume(&hs, 5);

    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let note = env.vault.join("ref/chat/recover.md");
    let note_body = fs::read_to_string(&note).expect("recovered ref note");
    assert!(
        note_body.contains("#task New follow up"),
        "converged refresh must import the current sidecar: {note_body}"
    );
    assert!(
        !note_body.contains("#task Old follow up"),
        "abandoned Failed draft must not survive: {note_body}"
    );
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert!(
        lines.len() >= 3,
        "initial plus Failed plus recovery subsets: {plan_log}"
    );
    assert!(
        lines.iter().all(|line| line.starts_with("locked=0")),
        "every planning pass stays outside writer locks:\n{plan_log}"
    );
}

#[test]
fn lock_stable_no_work_has_single_plan_line() {
    // Stable no-work control: with no edits between preparation and locks,
    // the lock window validates once and returns without reacquiring or
    // planning again.
    let temp = TempDir::new("bob-cli-scan-interleave-lock-stable-no-work");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/stable.pdf");
    write_textbundle(&pdf, "Stable", b"stable-asset", "text.md", None);
    assert_success(&run_scan(&env, &[]));
    let plan_log = temp.path().join("plan.log");
    let hs = Handshake::new(temp.path(), "hs2");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "after_prepare",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        1,
        "stable no-work plans once and never refreshes: {plan_log}"
    );
    assert!(
        lines[0].starts_with("locked=0 count=1 "),
        "initial planning stays unlocked: {plan_log}"
    );
}

#[test]
fn lock_global_change_is_not_discarded_as_no_work() {
    // A global membership change arriving between preparation and locks must
    // rebuild instead of returning no-work. The old branch discarded global
    // results before its no-work check.
    let temp = TempDir::new("bob-cli-scan-interleave-lock-global-no-work");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/solo.pdf");
    write_textbundle(&pdf, "Solo", b"solo-asset", "text.md", Some("Old task"));
    assert_success(&run_scan(&env, &[]));
    // Leave pending work so the second scan enters the lock window instead
    // of taking the lock-free no-work fast path.
    let sidecar = pdf.with_extension("textbundle").join("text.md");
    let body = fs::read_to_string(&sidecar).expect("sidecar");
    fs::write(&sidecar, same_length_replace(&body, "Old task", "New task"))
        .expect("stage work before the global change");

    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "after_prepare",
        false,
        Some(&plan_log),
    );
    wait_pause(&hs, 1);
    write_marker_pdf(&env.vault.join("lib/chat/added.pdf"), "Added");
    let lib_entries = entry_names(&env.vault.join("lib/chat"));
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    assert!(
        env.vault.join("ref/chat/added.md").is_file(),
        "added note missing, lib entries {lib_entries:?}:\n{}",
        format_output(&output)
    );
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert!(
        lines.len() >= 2,
        "global change must rebuild, never return no-work: {plan_log}"
    );
    assert!(
        lines.iter().all(|line| line.starts_with("locked=0")),
        "rebuild stays outside writer locks:\n{plan_log}"
    );
}

#[test]
fn preparation_and_lock_churn_share_one_budget() {
    // Combined preparation + lock churn shares one invocation budget: two
    // subset passes before the first lock, two more afterward, then the one
    // full rebuild, exhausting to `inputs_changed` without an intermediate
    // receipt. A maintenance writer can acquire its lock during a refresh.
    let temp = TempDir::new("bob-cli-scan-interleave-combined-budget");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/churn.pdf");
    write_textbundle(&pdf, "Churn", b"churn-asset", "text.md", Some("Old"));
    let sidecar = pdf.with_extension("textbundle").join("text.md");
    let hs = Handshake::new(temp.path(), "hs");
    let plan_log = temp.path().join("plan.log");
    let child = spawn_scan(
        &env,
        &["-f", "json"],
        &hs,
        "planning,before_evidence,before_refresh,after_prepare,before_lock",
        true,
        Some(&plan_log),
    );

    let mut current = "New".to_string();
    let flip = |current: &mut String| {
        let next = if current.as_str() == "New" {
            "Old"
        } else {
            "New"
        };
        let body = fs::read_to_string(&sidecar).expect("sidecar");
        fs::write(&sidecar, same_length_replace(&body, current, next))
            .expect("churn sidecar");
        *current = next.to_string();
    };

    // Initial planning and the first preparation mismatch.
    wait_pause(&hs, 1);
    resume(&hs, 1);
    wait_pause(&hs, 2);
    let body = fs::read_to_string(&sidecar).expect("sidecar");
    fs::write(&sidecar, same_length_replace(&body, "Old", "New"))
        .expect("initial sidecar edit");
    resume(&hs, 2);

    // Two preparation subset passes with churn, proving a maintenance
    // writer can enter during the first refresh.
    for pass in 0..2 {
        let seq_refresh = 3 + pass * 2;
        let stage = wait_pause(&hs, seq_refresh);
        assert!(
            stage.ends_with(":before_refresh"),
            "prep pass {pass} pre-snapshot: {stage}"
        );
        if pass == 0 {
            let _held = hold_vault_maintenance_lock(&env.lock);
        }
        resume(&hs, seq_refresh);
        let seq_plan = seq_refresh + 1;
        let stage = wait_pause(&hs, seq_plan);
        assert!(
            stage.ends_with(":planning"),
            "prep pass {pass} subset planning: {stage}"
        );
        flip(&mut current);
        resume(&hs, seq_plan);
    }

    // Third preparation pass converges without further edits.
    let stage = wait_pause(&hs, 7);
    assert!(
        stage.ends_with(":before_refresh"),
        "prep pass 2 pre-snapshot: {stage}"
    );
    {
        let _held = hold_vault_maintenance_lock(&env.lock);
    }
    resume(&hs, 7);
    let stage = wait_pause(&hs, 8);
    assert!(
        stage.ends_with(":planning"),
        "prep pass 2 planning: {stage}"
    );
    // No edit here: let preparation converge with three subsets used.
    resume(&hs, 8);

    // After preparation converges, the after_prepare gate triggers lock churn.
    let stage = wait_pause(&hs, 9);
    assert!(stage.ends_with(":after_prepare"), "lock gate: {stage}");
    flip(&mut current);
    resume(&hs, 9);

    // First lock acquisition sees the gate edit.
    let stage = wait_pause(&hs, 10);
    assert!(stage.ends_with(":before_lock"), "first lock: {stage}");
    resume(&hs, 10);

    // Lock subset refresh consumes the last subset allowance.
    let stage = wait_pause(&hs, 11);
    assert!(
        stage.ends_with(":before_refresh"),
        "lock refresh pre-snapshot: {stage}"
    );
    resume(&hs, 11);
    let stage = wait_pause(&hs, 12);
    assert!(
        stage.ends_with(":planning"),
        "lock refresh planning: {stage}"
    );
    flip(&mut current);
    resume(&hs, 12);

    // Exhausted subsets trigger the one full rebuild. Churn during the
    // rebuild planning leaves a persistent mismatch with no budget left.
    let stage = wait_pause(&hs, 13);
    assert!(
        stage.ends_with(":planning"),
        "bounded fallback rebuild planning: {stage}"
    );
    flip(&mut current);
    resume(&hs, 13);
    let stage = wait_pause(&hs, 14);
    assert!(
        stage.ends_with(":before_evidence"),
        "rebuild pre-evidence: {stage}"
    );
    resume(&hs, 14);
    let output = child.wait();
    assert_eq!(
        output.status.code(),
        Some(1),
        "sustained churn must exhaust the shared budget:\n{}",
        format_output(&output)
    );
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "inputs_changed");
    assert!(
        !scan_receipt_path(&env.state).exists(),
        "abandoned retry must not publish an intermediate receipt"
    );
    let plan_log = fs::read_to_string(&plan_log).expect("plan log");
    let lines = plan_log.lines().collect::<Vec<_>>();
    assert_eq!(
        lines.len(),
        6,
        "initial + four subsets + one rebuild across preparation and locks:\n{plan_log}"
    );
    assert!(
        lines.iter().all(|line| line.starts_with("locked=0")),
        "every refresh plans outside writer locks:\n{plan_log}"
    );
}

#[test]
fn lock_destination_change_fails_closed_not_no_work() {
    // A destination-asset edit between preparation and locks must fail
    // closed with `scan_failed`, never return no-work.
    let temp = TempDir::new("bob-cli-scan-interleave-lock-dest-no-work");
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let pdf = env.vault.join("lib/chat/live.pdf");
    write_textbundle(&pdf, "Live", b"asset-v1", "text.md", Some("Old task"));
    assert_success(&run_scan(&env, &[]));
    // Stage pending work so the scan enters the lock window; otherwise the
    // lock-free no-work fast path would ignore the later vandalism.
    let sidecar = pdf.with_extension("textbundle").join("text.md");
    let body = fs::read_to_string(&sidecar).expect("sidecar");
    fs::write(&sidecar, same_length_replace(&body, "Old task", "New task"))
        .expect("stage work before vandalism");
    let assets = env.vault.join("ref/chat/live.assets");
    let dest = first_asset_path(&assets);

    let hs = Handshake::new(temp.path(), "hs");
    let child =
        spawn_scan(&env, &["-f", "json"], &hs, "after_prepare", false, None);
    wait_pause(&hs, 1);
    fs::write(&dest, b"asset-vX").expect("vandalize dest between prepare/lock");
    resume(&hs, 1);
    let output = child.wait();
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let document = scan_json_stdout(&output);
    assert_eq!(document["error"]["code"], "scan_failed");
}

#[cfg(unix)]
fn chmod_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap_or_else(
        |error| panic!("chmod {:o} {}: {error}", mode, path.display()),
    );
}

#[cfg(unix)]
fn host_can_read_mode_000(path: &Path) -> bool {
    chmod_mode(path, 0o000);
    fs::read(path).is_ok()
}

fn scoped_isolation_vault(
    temp: &TempDir,
) -> (ScanEnv, PathBuf, PathBuf, PathBuf, PathBuf) {
    let env = ScanEnv {
        vault: temp.path().join("vault"),
        state: temp.path().join("state"),
        lock: temp.path().join("bob_sync.lock"),
    };
    write_area_note(&env.vault.join("obsidian.md"), "Obsidian");
    let selected = env.vault.join("lib/chat/live.pdf");
    let other = env.vault.join("lib/chat/other.pdf");
    write_textbundle(
        &selected,
        "Live",
        b"asset-v1",
        "text.md",
        Some("Old task"),
    );
    write_marker_pdf(&other, "Other");
    assert_success(&run_scan(&env, &[]));
    let xlib_dir = env.vault.join("xlib/chat");
    fs::create_dir_all(&xlib_dir).expect("xlib");
    let xlib_pdf = xlib_dir.join("queued.pdf");
    write_marker_pdf(&xlib_pdf, "Queued");
    let intake_status = env.state.join("bob-cli/ref/intake-status.json");
    fs::create_dir_all(intake_status.parent().expect("status parent"))
        .expect("status dir");
    write_file(&intake_status, "SCOPED-INTAKE-SENTINEL\n");
    (env, selected, other, xlib_dir, xlib_pdf)
}

#[test]
fn scoped_refresh_keeps_xlib_and_unselected_bytes_closed() {
    let temp = TempDir::new("bob-cli-scan-interleave-scoped-refresh");
    let (env, selected, other, xlib_dir, xlib_pdf) =
        scoped_isolation_vault(&temp);
    let other_note = env.vault.join("ref/chat/other.md");
    let other_before = fs::read_to_string(&other_note).expect("other note");
    let intake_status = env.state.join("bob-cli/ref/intake-status.json");
    let intake_before = fs::read_to_string(&intake_status).expect("intake");
    let sidecar = selected.with_extension("textbundle").join("text.md");
    #[cfg(unix)]
    {
        if host_can_read_mode_000(&other) {
            chmod_mode(&other, 0o644);
            return;
        }
        chmod_mode(&other, 0o000);
        chmod_mode(&xlib_dir, 0o000);
    }
    let hs = Handshake::new(temp.path(), "scoped-refresh");
    let mut command = bob_command();
    command
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("-p")
        .arg(path_str(&selected));
    apply_scan_env(&mut command, &env)
        .env("BOB_REF_SCAN_TEST_PAUSE", "before_evidence")
        .env("BOB_REF_SCAN_TEST_READY", &hs.ready)
        .env("BOB_REF_SCAN_TEST_GO", &hs.go)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = SpawnedScan {
        child: Some(command.spawn().expect("spawn scoped refresh")),
    };
    wait_pause(&hs, 1);
    let body = fs::read_to_string(&sidecar).expect("sidecar");
    fs::write(&sidecar, same_length_replace(&body, "Old task", "New task"))
        .expect("edit selected sidecar");
    resume(&hs, 1);
    let output = child.wait();
    #[cfg(unix)]
    {
        chmod_mode(&xlib_dir, 0o755);
        chmod_mode(&other, 0o644);
    }
    assert_success(&output);
    let document = scan_json_stdout(&output);
    assert_eq!(
        document["scope"],
        serde_json::json!({"kind": "pdfs", "pdfs": ["lib/chat/live.pdf"]}),
    );
    assert_eq!(
        fs::read_to_string(&other_note).expect("other after"),
        other_before,
        "unselected note must stay untouched"
    );
    assert_eq!(
        fs::read_to_string(&intake_status).expect("intake after"),
        intake_before,
        "scoped refresh must not rewrite intake health"
    );
    assert!(xlib_pdf.is_file(), "scoped refresh must not drain xlib");
}

#[test]
fn scoped_rebuild_keeps_xlib_and_unselected_bytes_closed() {
    let temp = TempDir::new("bob-cli-scan-interleave-scoped-rebuild");
    let (env, selected, other, xlib_dir, xlib_pdf) =
        scoped_isolation_vault(&temp);
    let other_note = env.vault.join("ref/chat/other.md");
    let other_before = fs::read_to_string(&other_note).expect("other note");
    let intake_status = env.state.join("bob-cli/ref/intake-status.json");
    let intake_before = fs::read_to_string(&intake_status).expect("intake");
    let orphan = env.vault.join("ref/chat/orphan.md");
    #[cfg(unix)]
    {
        if host_can_read_mode_000(&other) {
            chmod_mode(&other, 0o644);
            return;
        }
        chmod_mode(&other, 0o000);
        chmod_mode(&xlib_dir, 0o000);
    }
    let hs = Handshake::new(temp.path(), "scoped-rebuild");
    let mut command = bob_command();
    command
        .arg("ref")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("-p")
        .arg(path_str(&selected));
    apply_scan_env(&mut command, &env)
        .env("BOB_REF_SCAN_TEST_PAUSE", "before_evidence")
        .env("BOB_REF_SCAN_TEST_READY", &hs.ready)
        .env("BOB_REF_SCAN_TEST_GO", &hs.go)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = SpawnedScan {
        child: Some(command.spawn().expect("spawn scoped rebuild")),
    };
    wait_pause(&hs, 1);
    write_file(&orphan, "# Orphan\n\n- [ ] stray #ref ^abc123\n");
    resume(&hs, 1);
    let output = child.wait();
    #[cfg(unix)]
    {
        chmod_mode(&xlib_dir, 0o755);
        chmod_mode(&other, 0o644);
    }
    assert_success(&output);
    let document = scan_json_stdout(&output);
    assert_eq!(
        document["scope"],
        serde_json::json!({"kind": "pdfs", "pdfs": ["lib/chat/live.pdf"]}),
    );
    assert_eq!(
        fs::read_to_string(&other_note).expect("other after"),
        other_before
    );
    assert_eq!(
        fs::read_to_string(&intake_status).expect("intake after"),
        intake_before
    );
    assert!(xlib_pdf.is_file(), "scoped rebuild must not drain xlib");
}
