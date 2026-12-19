//! `bob ref jobs` spool, worker, and list tests.
//!
//! Every test isolates `XDG_STATE_HOME`, the vault-sync lock, and the
//! config file through `bob_command()`, and never touches the network:
//! fake curl serves every fetch and `FakeClip` answers every adapter
//! call. The kick stays off except in the kick's own unit tests.

use super::audible_fake::{
    fixture as audible_fixture, FakeAudible, ASIN as AUDIBLE_ASIN,
    CANONICAL as AUDIBLE_CANONICAL, STEM as AUDIBLE_STEM,
    TITLE as AUDIBLE_TITLE,
};
use super::fake_clip::*;
use super::spotify_fake::{FakeSpotify, CANONICAL, ID, STEM, TITLE};
use super::youtube_fake::{
    FakeYoutube, LONG_CANONICAL, LONG_ID, SHORT_CANONICAL, SHORT_CLEAN_TITLE,
    SHORT_ID, SHORT_RAW_TITLE, SHORT_STEM,
};
use crate::support::*;
use std::fs;

const ARTICLE_URL: &str = "https://example.com/post";
const FIXED_CREATED_AT: &str = "2026-10-07T14:30:12-04:00";
const TASK_LINE: &str =
    "- [ ] #task https://example.com/post [created::2026-10-07]";

fn state_dir(temp: &TempDir) -> std::path::PathBuf {
    temp.path().join("state")
}

fn jobs_command(
    temp: &TempDir,
    vault: &std::path::Path,
    args: &[&str],
) -> std::process::Command {
    let mut command = bob_command();
    command.env("XDG_STATE_HOME", state_dir(temp));
    command.env("BOB_DIR", vault);
    command.env("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0");
    command.arg("ref").arg("jobs");
    for arg in args {
        command.arg(arg);
    }
    command
}

fn seed_pending(
    temp: &TempDir,
    vault: &std::path::Path,
    id: &str,
    created_at: &str,
) -> std::path::PathBuf {
    seed_pending_with_url(temp, vault, id, created_at, ARTICLE_URL, TASK_LINE)
}

fn seed_pending_with_url(
    temp: &TempDir,
    vault: &std::path::Path,
    id: &str,
    created_at: &str,
    url: &str,
    task_line: &str,
) -> std::path::PathBuf {
    seed_pending_with_parent(
        temp,
        vault,
        id,
        created_at,
        url,
        task_line,
        Some("mac_inbox"),
        "mac_inbox.md",
    )
}

#[allow(clippy::too_many_arguments)]
fn seed_pending_with_parent(
    temp: &TempDir,
    vault: &std::path::Path,
    id: &str,
    created_at: &str,
    url: &str,
    task_line: &str,
    parent: Option<&str>,
    relative_target: &str,
) -> std::path::PathBuf {
    let pending = state_dir(temp).join("bob-cli/ref/jobs/pending");
    fs::create_dir_all(&pending).expect("create pending dir");
    let path = pending.join(format!("{id}.json"));
    let mut job = serde_json::json!({
        "schema_version": 1,
        "id": id,
        "created_at": created_at,
        "source": "capture",
        "bob_dir": vault,
        "url": url,
        "cleaned_url": url,
        "dedupe_key": url,
        "display": url.trim_start_matches("https://").trim_start_matches("http://"),
        "route_hint": "article",
        "attempts": 0,
        "fallback": {
            "relative_target": relative_target,
            "task_line": task_line,
        },
    });
    if let Some(parent) = parent {
        job["parent"] = serde_json::json!(parent);
    }
    fs::write(&path, serde_json::to_vec_pretty(&job).expect("encode job"))
        .expect("seed pending job");
    path
}

/// Seed a Spotify episode job whose original URL still carries `?t=`.
fn seed_pending_spotify(
    temp: &TempDir,
    vault: &std::path::Path,
    id: &str,
    original: &str,
) -> std::path::PathBuf {
    let pending = state_dir(temp).join("bob-cli/ref/jobs/pending");
    fs::create_dir_all(&pending).expect("create pending dir");
    let path = pending.join(format!("{id}.json"));
    let job = serde_json::json!({
        "schema_version": 1,
        "id": id,
        "created_at": FIXED_CREATED_AT,
        "source": "capture",
        "bob_dir": vault,
        "url": original,
        "cleaned_url": CANONICAL,
        "dedupe_key": CANONICAL,
        "display": format!("open.spotify.com/episode/{ID}"),
        "route_hint": "podcast",
        "listen": true,
        "parent": "mac_inbox",
        "attempts": 0,
        "fallback": {
            "relative_target": "mac_inbox.md",
            "task_line": format!(
                "- [ ] #task {original} [created::2026-10-07]"
            ),
        },
    });
    fs::write(&path, serde_json::to_vec_pretty(&job).expect("encode job"))
        .expect("seed pending Spotify job");
    path
}

/// Seed an Audible book job whose original URL is the canonical book
/// link; `listen` proves ingest ignores `%l` on books.
fn seed_pending_audible(
    temp: &TempDir,
    vault: &std::path::Path,
    id: &str,
    listen: bool,
) -> std::path::PathBuf {
    let pending = state_dir(temp).join("bob-cli/ref/jobs/pending");
    fs::create_dir_all(&pending).expect("create pending dir");
    let path = pending.join(format!("{id}.json"));
    let job = serde_json::json!({
        "schema_version": 1,
        "id": id,
        "created_at": FIXED_CREATED_AT,
        "source": "capture",
        "bob_dir": vault,
        "url": AUDIBLE_CANONICAL,
        "cleaned_url": AUDIBLE_CANONICAL,
        "dedupe_key": AUDIBLE_CANONICAL,
        "display": "audible.com/pd/1250834384",
        "route_hint": "audiobook",
        "listen": listen,
        "parent": "mac_inbox",
        "attempts": 0,
        "fallback": {
            "relative_target": "mac_inbox.md",
            "task_line": format!(
                "- [ ] #task {AUDIBLE_CANONICAL} [created::2026-10-07]"
            ),
        },
    });
    fs::write(&path, serde_json::to_vec_pretty(&job).expect("encode job"))
        .expect("seed pending Audible job");
    path
}

fn seed_pending_youtube(
    temp: &TempDir,
    vault: &std::path::Path,
    id: &str,
    original_url: &str,
    canonical_url: &str,
    listen: bool,
) -> std::path::PathBuf {
    let pending = state_dir(temp).join("bob-cli/ref/jobs/pending");
    fs::create_dir_all(&pending).expect("create pending dir");
    let path = pending.join(format!("{id}.json"));
    let display = canonical_url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let job = serde_json::json!({
        "schema_version": 1,
        "id": id,
        "created_at": FIXED_CREATED_AT,
        "source": "capture",
        "bob_dir": vault,
        "url": original_url,
        "cleaned_url": canonical_url,
        "dedupe_key": canonical_url,
        "display": display,
        "route_hint": "video",
        "listen": listen,
        "parent": "mac_inbox",
        "attempts": 0,
        "fallback": {
            "relative_target": "mac_inbox.md",
            "task_line": format!(
                "- [ ] #task {original_url} [created::2026-10-07]"
            ),
        },
    });
    fs::write(&path, serde_json::to_vec_pretty(&job).expect("encode job"))
        .expect("seed pending YouTube job");
    path
}

fn stage_book_source_view(temp: &TempDir, adapter: &FakeClip) {
    let render = temp.path().join("render");
    fs::create_dir_all(&render).expect("create render dir");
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
    adapter.respond_render(&serde_json::to_string(&response).expect("JSON"));
}

fn stage_episode_source_view(temp: &TempDir, adapter: &FakeClip) {
    let render = temp.path().join("render");
    fs::create_dir_all(&render).expect("create render dir");
    let source = render.join("source.html");
    fs::write(
        &source,
        format!(
            "<!DOCTYPE html><html><body><article><h1>{TITLE}</h1>\
             <p>The Pragmatic Engineer</p><h2>Show notes</h2>\
             <p>Read the <a href=\"https://newsletter.pragmaticengineer.com/\">deepdives</a>.</p>\
             <ul><li>3:17 How Harjot shipped</li></ul>\
             <h2>Sponsors</h2><p>turbopuffer</p></article></body></html>"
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
    adapter.respond_render(&serde_json::to_string(&response).expect("JSON"));
}

fn seed_running(
    temp: &TempDir,
    vault: &std::path::Path,
    id: &str,
    attempts: u32,
) {
    let pending = seed_pending(temp, vault, id, FIXED_CREATED_AT);
    let running = state_dir(temp).join("bob-cli/ref/jobs/running");
    fs::create_dir_all(&running).expect("create running dir");
    let mut job: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&pending).expect("read job"))
            .expect("parse job");
    job["attempts"] = serde_json::json!(attempts);
    job["started_at"] = serde_json::json!(FIXED_CREATED_AT);
    fs::write(
        running.join(format!("{id}.json")),
        serde_json::to_vec_pretty(&job).expect("encode job"),
    )
    .expect("seed running job");
    fs::remove_file(&pending).expect("remove pending copy");
}

fn write_article_curl(
    dir: &std::path::Path,
    slow_secs: u64,
) -> std::path::PathBuf {
    let path = dir.join("fake-curl.sh");
    let mut script = String::from(
        "#!/bin/sh\ndest=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\n  url=\"$arg\"\ndone\n",
    );
    if slow_secs > 0 {
        script.push_str(&format!("sleep {slow_secs}\n"));
    }
    script.push_str(
        "case \"$url\" in\n  *\"example.com\"*)\n    printf '<html><body>article</body></html>' > \"$dest\"\n    printf '200\\ntext/html; charset=utf-8\\n\\n'\n    ;;\n  *)\n    printf '404\\ntext/html\\n\\n'\n    ;;\nesac\n",
    );
    write_executable(&path, &script);
    path
}

fn done_contents(temp: &TempDir) -> String {
    fs::read_to_string(state_dir(temp).join("bob-cli/ref/jobs/done.jsonl"))
        .unwrap_or_default()
}

#[test]
fn ref_jobs_bare_lists_empty_vault_state() {
    let temp = TempDir::new("bob-cli-ref-jobs-empty");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    for args in [&[][..], &["list"][..]] {
        let output = jobs_command(&temp, &vault, args)
            .output()
            .expect("run bob ref jobs");
        assert_success(&output);
        assert_eq!(
            stdout(&output),
            "bob ref · jobs · nothing pending · nothing in the last 7 days\n",
            "args {args:?}:\n{}",
            format_output(&output)
        );
    }

    // Bare flags rewrite to `list` too.
    let output = jobs_command(&temp, &vault, &["-f", "json"])
        .output()
        .expect("run bob ref jobs -f json");
    assert_success(&output);
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("parse json");
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["jobs"], serde_json::json!([]));
    for key in [
        "pending",
        "clipping",
        "ingested",
        "clipped",
        "in_library",
        "already_queued",
        "fell_back",
        "stuck",
    ] {
        assert_eq!(parsed["summary"][key], 0, "summary.{key}");
    }
}

#[test]
fn ref_jobs_group_flag_before_jobs_lists() {
    let temp = TempDir::new("bob-cli-ref-jobs-group-flag");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    for args in [&["-n", "jobs"][..], &["--no-hooks", "jobs"][..]] {
        let mut command = bob_command();
        command.env("XDG_STATE_HOME", state_dir(&temp));
        command.env("BOB_DIR", &vault);
        command.arg("ref");
        for arg in args {
            command.arg(arg);
        }
        let output = command.output().expect("run bob ref with group flag");
        assert_success(&output);
        assert_eq!(
            stdout(&output),
            "bob ref · jobs · nothing pending · nothing in the last 7 days\n",
            "args {args:?}:\n{}",
            format_output(&output)
        );
    }
}

#[test]
fn ref_jobs_run_clips_a_seeded_article() {
    let temp = TempDir::new("bob-cli-ref-jobs-clip");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path(), 0);
    seed_pending(&temp, &vault, "20261007T143012-aaaaaa", FIXED_CREATED_AT);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("⟳ clipping example.com/post…")
            && report.contains(
                "✓ clipped example.com/post → xlib/blogs/symphony_spec.pdf"
            )
            && report.contains("ok 1 clipped"),
        "{report}"
    );
    // `post` is a skipped URL segment, so create's stem rule falls
    // back to the adapter title (`symphony_spec`).
    assert!(
        vault.join("xlib/blogs/symphony_spec.pdf").is_file(),
        "intake PDF was clipped"
    );
    assert!(
        !state_dir(&temp)
            .join("bob-cli/ref/jobs/pending/20261007T143012-aaaaaa.json")
            .exists(),
        "pending job file is gone"
    );
    let done = done_contents(&temp);
    assert!(
        done.contains("20261007T143012-aaaaaa")
            && done.contains("\"outcome\":\"created\"")
            && done.contains("xlib/blogs/symphony_spec.pdf"),
        "{done}"
    );
    assert!(fake.called(), "the adapter must clip the article");
}

#[test]
fn ref_jobs_run_falls_back_on_blocked() {
    let temp = TempDir::new("bob-cli-ref-jobs-blocked");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    fake.respond(&failure_response("blocked", "Bot wall", "try later"));
    let curl = write_article_curl(temp.path(), 0);
    seed_pending(&temp, &vault, "20261007T143012-bbbbbb", FIXED_CREATED_AT);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report
            .contains("↩ fell back example.com/post → mac_inbox.md (blocked:")
            && report.contains("ok 1 fell back"),
        "{report}"
    );
    let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
        .expect("read fallback target");
    assert!(
        inbox.contains(TASK_LINE) && inbox.contains("⚠️ Clip failed (blocked)"),
        "{inbox}"
    );
    assert!(
        inbox.contains(
            "retry: bob ref create https://example.com/post -P mac_inbox",
        ),
        "{inbox}"
    );
    let done = done_contents(&temp);
    assert!(
        done.contains("\"outcome\":\"fell_back\"")
            && done.contains("\"kind\":\"blocked\"")
            && done.contains("mac_inbox.md"),
        "{done}"
    );
}

#[test]
fn ref_jobs_fallback_bytes_match_capture_twin_vault() {
    let temp = TempDir::new("bob-cli-ref-jobs-twin");
    let vault_a = temp.path().join("vault-a");
    let vault_b = temp.path().join("vault-b");
    for vault in [&vault_a, &vault_b] {
        fs::create_dir_all(vault).expect("create vault");
    }
    // Routing is on in production; `-R` recovers the routing-off
    // task bytes the fallback must match.
    let captured = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(&vault_a)
        .arg("-R")
        .arg(ARTICLE_URL)
        .env("BOB_NOW", "2026-10-07 12:00:00")
        .output()
        .expect("run bob capture");
    assert_success(&captured);
    let expected =
        fs::read_to_string(vault_a.join("mac_inbox.md")).expect("read twin");
    let task_line = expected.lines().next().expect("task line").to_string();

    let fake = FakeClip::new(&temp, "fake");
    fake.respond(&failure_response("blocked", "Bot wall", "try later"));
    let curl = write_article_curl(temp.path(), 0);
    seed_pending_with_url(
        &temp,
        &vault_b,
        "20261007T143012-cccccc",
        FIXED_CREATED_AT,
        ARTICLE_URL,
        &task_line,
    );
    let output = jobs_command(&temp, &vault_b, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);

    let actual =
        fs::read_to_string(vault_b.join("mac_inbox.md")).expect("read target");
    let expected_lines: Vec<&str> = expected.lines().collect();
    let actual_lines: Vec<&str> = actual.lines().collect();
    assert_eq!(
        actual_lines.len(),
        expected_lines.len() + 1,
        "exactly the capture lines plus the ⚠️ child:\n{actual}"
    );
    assert_eq!(
        &actual_lines[..expected_lines.len()],
        &expected_lines[..],
        "capture bytes first:\n{actual}"
    );
    assert!(
        actual_lines[expected_lines.len()].contains("⚠️ Clip failed (blocked)")
            && actual_lines[expected_lines.len()].contains(
                "retry: bob ref create https://example.com/post -P mac_inbox"
            ),
        "fallback child last:\n{actual}"
    );
}

#[test]
fn ref_jobs_stale_running_once_is_requeued_and_clipped() {
    let temp = TempDir::new("bob-cli-ref-jobs-recover-once");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path(), 0);
    seed_running(&temp, &vault, "20261007T143012-dddddd", 0);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    assert!(
        stdout(&output).contains("ok 1 clipped"),
        "{}",
        format_output(&output)
    );
    let done = done_contents(&temp);
    assert!(done.contains("\"outcome\":\"created\""), "{done}");
    assert!(
        fs::read_dir(state_dir(&temp).join("bob-cli/ref/jobs/running"))
            .expect("read running")
            .next()
            .is_none(),
        "no stale running files remain"
    );
}

#[test]
fn ref_jobs_stale_running_twice_falls_back_without_clipping() {
    let temp = TempDir::new("bob-cli-ref-jobs-recover-twice");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    seed_running(&temp, &vault, "20261007T143012-eeeeee", 1);

    // The default harness adapter is missing: any clip attempt would
    // fail as `dependency`, so `internal` proves nothing clipped.
    let output = jobs_command(&temp, &vault, &["run"])
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    let done = done_contents(&temp);
    assert!(
        done.contains("\"outcome\":\"fell_back\"")
            && done.contains("\"kind\":\"internal\"")
            && done.contains("the clip worker stopped twice"),
        "{done}"
    );
    let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
        .expect("read fallback target");
    assert!(
        inbox.contains(TASK_LINE)
            && inbox.contains("⚠️ Clip failed (internal)"),
        "{inbox}"
    );
}

#[test]
fn ref_jobs_stuck_fallback_is_retried_without_clipping() {
    let temp = TempDir::new("bob-cli-ref-jobs-stuck");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let pending =
        seed_pending(&temp, &vault, "20261007T143012-ffffff", FIXED_CREATED_AT);
    let stuck = state_dir(&temp).join("bob-cli/ref/jobs/stuck");
    fs::create_dir_all(&stuck).expect("create stuck dir");
    let mut job: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&pending).expect("read job"))
            .expect("parse job");
    job["error"] = serde_json::json!({
        "kind": "timeout",
        "message": "timed out",
        "retryable": true,
    });
    job["fallback_error"] = serde_json::json!("disk was busy");
    fs::write(
        stuck.join("20261007T143012-ffffff.json"),
        serde_json::to_vec_pretty(&job).expect("encode job"),
    )
    .expect("seed stuck job");
    fs::remove_file(&pending).expect("remove pending copy");

    // No clip env at all: the retry must not touch the network.
    let output = jobs_command(&temp, &vault, &["run"])
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    assert!(
        stdout(&output).contains("ok 1 fell back"),
        "{}",
        format_output(&output)
    );
    let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
        .expect("read fallback target");
    assert!(
        inbox.contains(TASK_LINE) && inbox.contains("⚠️ Clip failed (timeout)"),
        "{inbox}"
    );
    assert!(
        fs::read_dir(&stuck).expect("read stuck").next().is_none(),
        "stuck job is gone"
    );
}

#[test]
fn ref_jobs_second_worker_exits_zero() {
    use fs2::FileExt;
    let temp = TempDir::new("bob-cli-ref-jobs-single-flight");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let root = state_dir(&temp).join("bob-cli/ref/jobs");
    fs::create_dir_all(&root).expect("create spool");
    let lock_path = root.join("worker.lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .expect("open worker lock");
    lock.try_lock_exclusive().expect("hold worker lock");

    let output = jobs_command(&temp, &vault, &["run"])
        .output()
        .expect("run second worker");
    assert_success(&output);
    assert!(
        stdout(&output).contains("another clip worker is running"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn ref_jobs_slow_clip_still_drains_a_late_job() {
    let temp = TempDir::new("bob-cli-ref-jobs-wakeup");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path(), 3);
    seed_pending(&temp, &vault, "20261007T143012-111111", FIXED_CREATED_AT);

    let mut child = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn worker");
    // Wait until the first job is claimed (the slow fetch holds the
    // worker), then queue a second job with no further kick.
    let running = state_dir(&temp).join("bob-cli/ref/jobs/running");
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let claimed = fs::read_dir(&running)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false);
        if claimed {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "worker never claimed the first job"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    seed_pending_with_url(
        &temp,
        &vault,
        "20261007T143012-222222",
        FIXED_CREATED_AT,
        "https://example.com/late",
        "- [ ] #task https://example.com/late [created::2026-10-07]",
    );
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(90);
    let status = loop {
        match child.try_wait().expect("poll worker") {
            Some(status) => break status,
            None => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "worker never exited"
                );
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    };
    assert!(status.success(), "worker exit: {status}");
    let done = done_contents(&temp);
    assert!(
        done.contains("20261007T143012-111111")
            && done.contains("20261007T143012-222222"),
        "one pass drained both jobs:\n{done}"
    );
}

#[test]
fn ref_jobs_list_windows_and_json() {
    use chrono::{Local, SecondsFormat};
    let temp = TempDir::new("bob-cli-ref-jobs-window");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let now = Local::now().to_rfc3339_opts(SecondsFormat::Secs, false);
    let done_path = state_dir(&temp).join("bob-cli/ref/jobs/done.jsonl");
    fs::create_dir_all(done_path.parent().expect("parent"))
        .expect("create spool");
    fs::write(
        &done_path,
        format!(
            "{{\"schema_version\":1,\"id\":\"old-1\",\"url\":\"https://example.com/old\",\"cleaned_url\":\"https://example.com/old\",\"display\":\"example.com/old\",\"outcome\":\"created\",\"pdf\":\"xlib/blogs/old.pdf\",\"created_at\":\"2020-01-01T00:00:00-05:00\",\"finished_at\":\"2020-01-02T00:00:00-05:00\"}}\n\
             {{\"schema_version\":1,\"id\":\"new-1\",\"url\":\"https://example.com/new\",\"cleaned_url\":\"https://example.com/new\",\"display\":\"example.com/new\",\"outcome\":\"created\",\"pdf\":\"xlib/blogs/new.pdf\",\"created_at\":\"{now}\",\"finished_at\":\"{now}\"}}\n",
        ),
    )
    .expect("seed done log");
    seed_pending(&temp, &vault, "20261007T143012-333333", FIXED_CREATED_AT);

    let output = jobs_command(&temp, &vault, &[])
        .output()
        .expect("run bob ref jobs");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("1 pending · 1 clipped · last 7 days")
            && report.contains("example.com/post")
            && report.contains("example.com/new")
            && !report.contains("example.com/old"),
        "{report}"
    );

    let output = jobs_command(&temp, &vault, &["--all"])
        .output()
        .expect("run bob ref jobs --all");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("· all") && report.contains("example.com/old"),
        "{report}"
    );

    let output = jobs_command(&temp, &vault, &["-f", "json"])
        .output()
        .expect("run bob ref jobs -f json");
    assert_success(&output);
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("parse json");
    assert_eq!(parsed["summary"]["pending"], 1);
    assert_eq!(parsed["summary"]["clipped"], 1);
    assert_eq!(parsed["jobs"].as_array().expect("jobs").len(), 2);
}

fn commit_vault(vault: &std::path::Path) {
    // Git tracks no empty dirs: anchor the commit with a file the
    // doctor ignores.
    write_file(&vault.join("lib/.keep"), "");
    git_in(vault, ["init", "-q"]);
    configure_test_git_identity(vault);
    git_in(vault, ["add", "."]);
    git_in(vault, ["commit", "-q", "-m", "initial vault"]);
}

#[test]
fn ref_jobs_doctor_row_tracks_pending_and_stuck() {
    let temp = TempDir::new("bob-cli-ref-jobs-doctor");
    let vault = temp.path().join("vault");
    for dir in ["lib", "ref", "xlib"] {
        fs::create_dir_all(vault.join(dir)).expect("create vault dir");
    }
    commit_vault(&vault);
    let doctor = || {
        bob_command()
            .arg("ref")
            .arg("doctor")
            .arg("--no-hooks")
            .arg("-b")
            .arg(&vault)
            .env("XDG_STATE_HOME", state_dir(&temp))
            .output()
            .expect("run bob ref doctor")
    };

    let output = doctor();
    assert_success(&output);
    assert!(
        stdout(&output).contains("ref jobs: ok (nothing pending)"),
        "{}",
        format_output(&output)
    );

    // A two-hour-old pending job warns with the run hint.
    use chrono::{Duration, Local, SecondsFormat};
    let old = (Local::now() - Duration::hours(2))
        .to_rfc3339_opts(SecondsFormat::Secs, false);
    seed_pending(&temp, &vault, "20261007T143012-444444", &old);
    let output = doctor();
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "ref jobs: warn (1 pending · oldest 2 h · hint: bob ref jobs run)"
        ) && report.contains("warnings:"),
        "{report}"
    );
}

#[test]
fn ref_jobs_run_uses_job_bob_dir_not_env() {
    let temp = TempDir::new("bob-cli-ref-jobs-bob-dir");
    let vault = temp.path().join("vault");
    let note_dir = vault.join("ref/papers");
    fs::create_dir_all(&note_dir).expect("create ref dir");
    fs::write(
        note_dir.join("post.md"),
        "---\ntitle: Post\nsource_url: https://example.com/post\nsource_pdf: lib/papers/post.pdf\n---\n\n# Post\n",
    )
    .expect("write ref note");
    seed_pending(&temp, &vault, "20261007T143012-bobdir", FIXED_CREATED_AT);
    let sentinel = temp.path().join("sentinel-bob");

    let output = jobs_command(&temp, &sentinel, &["run"])
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("already in library"),
        "{}",
        format_output(&output)
    );
    let done = done_contents(&temp);
    assert!(
        done.contains("already_in_library") || done.contains("in_library"),
        "{done}"
    );
    assert!(
        !sentinel.exists(),
        "worker must use the job bob_dir, never $BOB_DIR",
    );
}

#[test]
fn ref_jobs_unwritable_running_fails_promptly() {
    let temp = TempDir::new("bob-cli-ref-jobs-unwritable");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let pending_path =
        seed_pending(&temp, &vault, "20261007T143012-999999", FIXED_CREATED_AT);
    // Block the `pending/` → `running/` claim with non-empty
    // directories at both the `running/` destination and the `stuck/`
    // park destination: the atomic install cannot rename onto a
    // non-empty directory, and the `running/` blocker cannot be parked
    // away either. (A mode-0500 `running/` dir does not work: the worker
    // resets spool modes to 0700 at startup. A lone `running/` blocker
    // does not work either: recovery parks it to `stuck/` and clears
    // the way.)
    let running = state_dir(&temp).join("bob-cli/ref/jobs/running");
    let stuck = state_dir(&temp).join("bob-cli/ref/jobs/stuck");
    fs::create_dir_all(&running).expect("create running dir");
    fs::create_dir_all(&stuck).expect("create stuck dir");
    for dir in [
        running.join("20261007T143012-999999.json"),
        stuck.join("20261007T143012-999999.json"),
    ] {
        fs::create_dir_all(&dir).expect("block destination");
        fs::write(dir.join("sentinel"), "block").expect("fill blocker");
    }

    let output = jobs_command(&temp, &vault, &["run"])
        .output()
        .expect("run bob ref jobs run");
    fs::remove_dir_all(running.join("20261007T143012-999999.json")).ok();
    fs::remove_dir_all(stuck.join("20261007T143012-999999.json")).ok();
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        pending_path.exists(),
        "failed claim leaves the job in pending/",
    );
}

#[test]
fn ref_jobs_run_falls_back_into_the_staged_parent() {
    // A job carrying a resolved parent clips under it: the failed clip
    // lands in the parent note and the retry names -P.
    let temp = TempDir::new("bob-cli-ref-jobs-parent");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    fake.respond(&failure_response("blocked", "Bot wall", "try later"));
    let curl = write_article_curl(temp.path(), 0);
    seed_pending_with_parent(
        &temp,
        &vault,
        "20261007T143012-aaaaab",
        FIXED_CREATED_AT,
        ARTICLE_URL,
        TASK_LINE,
        Some("sase"),
        "sase.md",
    );

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    assert!(
        stdout(&output).contains("↩ fell back example.com/post → sase.md"),
        "{}",
        format_output(&output)
    );
    let parent = fs::read_to_string(vault.join("sase.md"))
        .expect("read parent fallback target");
    assert!(
        parent.contains(TASK_LINE)
            && parent.contains(
                "retry: bob ref create https://example.com/post -P sase"
            ),
        "{parent}"
    );
    assert!(
        !vault.join("mac_inbox.md").exists(),
        "nothing falls back to the inbox when a parent is staged"
    );
    let done = done_contents(&temp);
    assert!(
        done.contains("\"outcome\":\"fell_back\"")
            && done.contains("\"parent\":\"sase\""),
        "{done}"
    );
}

#[test]
fn ref_jobs_run_parentless_job_uses_the_source_inbox() {
    // Jobs an older `bob` wrote carry no parent: the worker clips under
    // the source inbox and the retry names it.
    let temp = TempDir::new("bob-cli-ref-jobs-old-job");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    fake.respond(&failure_response("blocked", "Bot wall", "try later"));
    let curl = write_article_curl(temp.path(), 0);
    seed_pending_with_parent(
        &temp,
        &vault,
        "20261007T143012-aaaaac",
        FIXED_CREATED_AT,
        ARTICLE_URL,
        TASK_LINE,
        None,
        "mac_inbox.md",
    );

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
        .expect("read fallback target");
    assert!(
        inbox.contains(
            "retry: bob ref create https://example.com/post -P mac_inbox"
        ),
        "{inbox}"
    );
}

#[test]
fn ref_jobs_list_shows_the_parent() {
    let temp = TempDir::new("bob-cli-ref-jobs-list-parent");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    seed_pending(&temp, &vault, "20261007T143012-aaaaad", FIXED_CREATED_AT);

    let output = jobs_command(&temp, &vault, &["list"])
        .output()
        .expect("run bob ref jobs list");
    assert_success(&output);
    assert!(
        stdout(&output).contains("→ mac_inbox"),
        "{}",
        format_output(&output)
    );

    let output = jobs_command(&temp, &vault, &["list", "-f", "json"])
        .output()
        .expect("run bob ref jobs list -f json");
    assert_success(&output);
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("parse json");
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["jobs"][0]["parent"], "mac_inbox");
}

fn seed_jobs_git_vault(temp: &TempDir) -> std::path::PathBuf {
    let (vault, _remote, _peer) = init_vault_sync_pair(temp);
    write_file(
        &vault.join("mac_inbox.md"),
        "---\ntype: \"[[area]]\"\n---\n\n# Inbox\n",
    );
    write_file(&vault.join(".gitignore"), "/xlib/\n");
    git_in(&vault, ["add", ".gitignore", "mac_inbox.md"]);
    git_in(&vault, ["commit", "-q", "-m", "seed parent"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    vault
}

#[test]
fn ref_jobs_run_ingests_into_a_synced_vault() {
    let temp = TempDir::new("bob-cli-ref-jobs-ingest");
    let vault = seed_jobs_git_vault(&temp);
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path(), 0);
    seed_pending(&temp, &vault, "20261007T143012-aaaaaa", FIXED_CREATED_AT);
    let lock = temp.path().join("bob_sync.lock");
    let before =
        String::from_utf8(git_in(&vault, ["rev-parse", "HEAD"]).stdout)
            .expect("head is utf8");
    let before = before.trim().to_string();

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run with intake");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report
            .contains("✓ filed example.com/post → ref/blogs/symphony_spec.md")
            && report.contains("ok 1 filed"),
        "{report}"
    );
    assert!(vault.join("lib/blogs/symphony_spec.pdf").is_file());
    assert!(vault.join("ref/blogs/symphony_spec.md").is_file());
    assert!(!vault.join("xlib/blogs/symphony_spec.pdf").exists());
    let done = done_contents(&temp);
    assert!(
        done.contains("\"intake\":\"ingested\"")
            && done.contains("ref/blogs/symphony_spec.md"),
        "{done}"
    );
    let list = jobs_command(&temp, &vault, &["list"])
        .output()
        .expect("list ingested job");
    assert_success(&list);
    let listed = stdout(&list);
    assert!(
        listed.contains("filed") && listed.contains("example.com/post"),
        "{listed}"
    );
    assert!(
        !listed.contains("bob-ref-intake timer"),
        "filed rows must not show the queued drain footer: {listed}"
    );
    let head = String::from_utf8(git_in(&vault, ["rev-parse", "HEAD"]).stdout)
        .expect("head is utf8");
    let head = head.trim();
    let count = git_in(
        &vault,
        ["rev-list", "--count", &format!("{before}..{head}")],
    );
    assert_eq!(
        String::from_utf8_lossy(&count.stdout).trim(),
        "1",
        "jobs run must land exactly one ingest commit"
    );
    let subject = git_in(&vault, ["log", "-1", "--format=%s"]);
    assert_eq!(
        String::from_utf8_lossy(&subject.stdout).trim(),
        "bob ref jobs run: ingest blogs/symphony_spec"
    );
    let changed = git_in(
        &vault,
        ["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"],
    );
    let mut changed = String::from_utf8_lossy(&changed.stdout)
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    changed.sort();
    assert_eq!(
        changed,
        [
            "lib/blogs/symphony_spec.pdf",
            "mac_inbox.md",
            "ref/blogs/symphony_spec.md",
        ]
    );
}

#[test]
fn ref_jobs_run_saves_the_source_store_for_a_filed_article() {
    use super::web_source_store::{
        skip_unless_pandoc, stage_source_view, LINK_URI,
    };
    if skip_unless_pandoc("jobs run article source store") {
        return;
    }
    let temp = TempDir::new("bob-cli-ref-jobs-store");
    let vault = seed_jobs_git_vault(&temp);
    let fake = FakeClip::new(&temp, "fake");
    stage_source_view(&temp, &fake);
    let curl = write_article_curl(temp.path(), 0);
    seed_pending(&temp, &vault, "20261007T143012-aaaaaa", FIXED_CREATED_AT);
    let before =
        String::from_utf8(git_in(&vault, ["rev-parse", "HEAD"]).stdout)
            .expect("head is utf8");
    let before = before.trim().to_string();

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run with a source view");
    assert_success(&output);
    let report = stdout(&output);
    // `post` is a skipped segment, so the stem is the adapter title.
    assert!(
        report.contains(
            "✓ filed example.com/post → ref/blogs/fixture_article.md"
        ),
        "{report}"
    );
    // Ingest prints none of create's store report lines.
    assert!(
        !report.contains("source_markdown:")
            && !report.contains("code:")
            && !report.contains("links:"),
        "{report}"
    );
    assert!(
        !format_output(&output).contains("warning:"),
        "a clean store writes no warning: {}",
        format_output(&output)
    );

    let note = fs::read_to_string(vault.join("ref/blogs/fixture_article.md"))
        .expect("read filed note");
    let pointer = note
        .lines()
        .find_map(|line| line.strip_prefix("source_markdown: "))
        .unwrap_or_else(|| panic!("note must carry a pointer:\n{note}"))
        .trim()
        .trim_matches('"')
        .to_string();
    assert!(
        pointer.starts_with(".bob/ref-sources/blogs/fixture_article--")
            && pointer.ends_with("/source.md"),
        "{pointer}"
    );
    assert!(vault.join(&pointer).is_file(), "missing store: {pointer}");
    // The ingest commit carries the store unless the pre-sync already
    // committed it, so check the whole range.
    let committed = git_in(
        &vault,
        [
            "log",
            "--name-only",
            "--format=",
            &format!("{before}..HEAD"),
        ],
    );
    let committed = String::from_utf8_lossy(&committed.stdout).into_owned();
    let code_json = pointer.replace("/source.md", "/code.json");
    for required in [pointer.as_str(), code_json.as_str()] {
        assert!(
            committed.lines().any(|line| line == required),
            "{required} must be committed:\n{committed}"
        );
    }

    let links = bob_command()
        .args(["ref", "links", "fixture_article", "-f", "json"])
        .env("BOB_DIR", &vault)
        .output()
        .expect("run bob ref links");
    assert_success(&links);
    let value: serde_json::Value =
        serde_json::from_str(&stdout(&links)).expect("links JSON");
    assert_eq!(value["status"], "available", "{value}");
    assert_eq!(value["links"][0]["url"], LINK_URI, "{value}");
}

#[test]
fn ref_jobs_run_files_a_spotify_episode_through_the_dossier() {
    let temp = TempDir::new("bob-cli-ref-jobs-spotify");
    let vault = seed_jobs_git_vault(&temp);
    let spotify = FakeSpotify::new(&temp);
    let adapter = FakeClip::new(&temp, "fake");
    stage_episode_source_view(&temp, &adapter);
    let original = format!("{CANONICAL}?t=1235");
    seed_pending_spotify(&temp, &vault, "20261007T143012-ep0001", &original);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &adapter.path)
        .env("BOB_HIGHLIGHTS_CURL", &spotify.curl)
        .env("FAKE_CURL_ROOT", &spotify.root)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run for a Spotify episode");
    assert_success(&output);
    let report = stdout(&output);
    let display = format!("open.spotify.com/episode/{ID}");
    assert!(
        report.contains(&format!("✓ filed {display} → ref/podcasts/{STEM}.md"))
            && report.contains("ok 1 filed"),
        "{report}"
    );
    assert!(
        !report.contains("companion audio") && !report.contains("listen"),
        "ingest ignores %l on a Spotify episode:\n{report}"
    );

    let note =
        fs::read_to_string(vault.join(format!("ref/podcasts/{STEM}.md")))
            .expect("read filed podcast note");
    assert!(
        note.contains(&format!("source_url: \"{CANONICAL}\""))
            && note.contains(&format!("id: {STEM}")),
        "{note}"
    );
    assert!(
        vault.join(format!("lib/podcasts/{STEM}.pdf")).is_file(),
        "the dossier PDF lands in the library"
    );
    if std::process::Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        assert!(
            note.lines().any(|line| line
                .starts_with("source_markdown: .bob/ref-sources/podcasts/")),
            "the source store pointer rides intake:\n{note}"
        );
    }

    let payload = adapter.rendered_article();
    assert_eq!(payload["kind"], "podcast_episode", "{payload}");
    assert_eq!(payload["source_url"], CANONICAL, "{payload}");
    assert_eq!(payload["episode"]["shared_at_secs"], 1235, "{payload}");
    assert_eq!(payload["episode"]["listen_url"], CANONICAL, "{payload}");
    assert_eq!(
        payload["episode"]["transcript"]["format"], "vtt",
        "{payload}"
    );

    let done = done_contents(&temp);
    assert!(
        done.contains("\"intake\":\"ingested\"")
            && done.contains(&format!("ref/podcasts/{STEM}.md")),
        "{done}"
    );
}

#[test]
fn ref_jobs_run_files_an_audible_book_through_the_dossier() {
    let temp = TempDir::new("bob-cli-ref-jobs-audible");
    let vault = seed_jobs_git_vault(&temp);
    let audible = FakeAudible::new(&temp);
    let adapter = FakeClip::new(&temp, "fake");
    stage_book_source_view(&temp, &adapter);
    seed_pending_audible(&temp, &vault, "20261007T143012-audible", true);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &adapter.path)
        .env("BOB_HIGHLIGHTS_CURL", &audible.curl)
        .env("FAKE_CURL_ROOT", &audible.root)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run for an Audible book");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(&format!(
            "✓ filed audible.com/pd/1250834384 → ref/books/{AUDIBLE_STEM}.md"
        )) && report.contains("ok 1 filed"),
        "{report}"
    );
    assert!(
        !report.contains("companion audio") && !report.contains("listen"),
        "ingest ignores %l on an Audible book:\n{report}"
    );

    let note =
        fs::read_to_string(vault.join(format!("ref/books/{AUDIBLE_STEM}.md")))
            .expect("read filed audiobook note");
    assert!(
        note.contains(&format!("source_url: \"{AUDIBLE_CANONICAL}\""))
            && note.contains(&format!("id: {AUDIBLE_STEM}"))
            && note.contains("narrator: \"Oliver Burkeman\"")
            && note.contains("duration_minutes: 373"),
        "{note}"
    );
    assert!(
        vault
            .join(format!("lib/books/{AUDIBLE_STEM}.pdf"))
            .is_file(),
        "the dossier PDF lands in the library"
    );
    if std::process::Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        assert!(
            note.lines().any(|line| line
                .starts_with("source_markdown: .bob/ref-sources/books/")),
            "the source store pointer rides intake:\n{note}"
        );
    }

    let payload = adapter.rendered_article();
    assert_eq!(payload["kind"], "audiobook", "{payload}");
    assert_eq!(payload["source_url"], AUDIBLE_CANONICAL, "{payload}");
    assert_eq!(payload["audiobook"]["asin"], AUDIBLE_ASIN, "{payload}");
    assert_eq!(payload["audiobook"]["duration_minutes"], 373, "{payload}");

    let done = done_contents(&temp);
    assert!(
        done.contains("\"intake\":\"ingested\"")
            && done.contains(&format!("ref/books/{AUDIBLE_STEM}.md")),
        "{done}"
    );
}

#[test]
fn ref_jobs_run_fails_an_audible_series_permanently() {
    let temp = TempDir::new("bob-cli-ref-jobs-audible-series");
    let vault = seed_jobs_git_vault(&temp);
    let audible = FakeAudible::new(&temp);
    audible.serve_file(
        "catalog",
        200,
        "application/json",
        &audible_fixture("catalog_series.json"),
    );
    let adapter = FakeClip::new(&temp, "fake");
    stage_book_source_view(&temp, &adapter);
    seed_pending_audible(&temp, &vault, "20261007T143012-series", false);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &adapter.path)
        .env("BOB_HIGHLIGHTS_CURL", &audible.curl)
        .env("FAKE_CURL_ROOT", &audible.root)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run for an Audible series");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "↩ fell back audible.com/pd/1250834384 → mac_inbox.md (unsupported_content:"
        ) && report.contains("ok 1 fell back"),
        "{report}"
    );
    let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
        .expect("read fallback target");
    assert!(
        inbox.contains("⚠️ Clip failed (unsupported_content)")
            && inbox.contains("Audible series are not references"),
        "{inbox}"
    );
    assert!(
        !vault.join("xlib/books").exists() && !vault.join("lib/books").exists(),
        "a refused series files nothing"
    );
    assert!(
        !adapter.called(),
        "a refused series never reaches the adapter"
    );
    let done = done_contents(&temp);
    assert!(
        done.contains("\"outcome\":\"fell_back\"")
            && done.contains("\"kind\":\"unsupported_content\""),
        "{done}"
    );
}

#[test]
fn ref_jobs_run_keeps_transient_audible_failures_retryable() {
    let temp = TempDir::new("bob-cli-ref-jobs-audible-503");
    let vault = seed_jobs_git_vault(&temp);
    let audible = FakeAudible::new(&temp);
    audible.serve("catalog", 503, "text/html", b"down");
    audible.serve("page", 503, "text/html", b"down");
    let adapter = FakeClip::new(&temp, "fake");
    stage_book_source_view(&temp, &adapter);
    seed_pending_audible(&temp, &vault, "20261007T143012-outage", false);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &adapter.path)
        .env("BOB_HIGHLIGHTS_CURL", &audible.curl)
        .env("FAKE_CURL_ROOT", &audible.root)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run for an Audible outage");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "↩ fell back audible.com/pd/1250834384 → mac_inbox.md (http_status:"
        ) && report.contains("ok 1 fell back"),
        "{report}"
    );
    let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
        .expect("read fallback target");
    assert!(
        inbox.contains("⚠️ Clip failed (http_status)")
            && !inbox.contains("unsupported_content"),
        "{inbox}"
    );
    assert!(
        !vault.join("xlib/books").exists() && !vault.join("lib/books").exists(),
        "a transient Audible outage files nothing"
    );
    assert!(
        !adapter.called(),
        "a transient Audible outage never reaches the adapter"
    );
    let done = done_contents(&temp);
    assert!(
        done.contains("\"outcome\":\"fell_back\"")
            && done.contains("\"kind\":\"http_status\"")
            && done.contains("\"retryable\":true"),
        "{done}"
    );
}

#[test]
fn ref_jobs_run_queued_article_store_is_adopted_at_scan() {
    use super::scan_intake::scan_command;
    use super::web_source_store::{skip_unless_pandoc, stage_source_view};
    if skip_unless_pandoc("jobs run queued article source store") {
        return;
    }
    let temp = TempDir::new("bob-cli-ref-jobs-store-queued");
    let vault = seed_jobs_git_vault(&temp);
    let fake = FakeClip::new(&temp, "fake");
    stage_source_view(&temp, &fake);
    let curl = write_article_curl(temp.path(), 0);
    seed_pending(&temp, &vault, "20261007T143012-aaaaaa", FIXED_CREATED_AT);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run with intake off");
    assert_success(&output);
    assert!(vault.join("xlib/blogs/fixture_article.pdf").is_file());
    let stores = vault.join(".bob/ref-sources/blogs");
    let store_dirs: Vec<String> = fs::read_dir(&stores)
        .expect("the queued capture still saves its store")
        .map(|entry| {
            entry
                .expect("store entry")
                .file_name()
                .into_string()
                .unwrap()
        })
        .collect();
    assert_eq!(store_dirs.len(), 1, "{store_dirs:?}");
    let pointer = format!(".bob/ref-sources/blogs/{}/source.md", store_dirs[0]);

    let output = scan_command(&temp, &vault, &["-i"])
        .output()
        .expect("drain the queued article");
    assert_success(&output);
    let filed = fs::read_to_string(vault.join("ref/blogs/fixture_article.md"))
        .expect("read drained note");
    assert!(
        filed
            .lines()
            .any(|line| line.trim() == format!("source_markdown: {pointer}")),
        "scan adopts the store by PDF digest:\n{filed}"
    );
}

#[test]
fn ref_jobs_run_rejects_an_invalid_ingest_on_create_env_before_xlib_write() {
    let temp = TempDir::new("bob-cli-ref-jobs-invalid-env");
    let vault = seed_jobs_git_vault(&temp);
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path(), 0);
    seed_pending(&temp, &vault, "20261007T143012-aaaaaa", FIXED_CREATED_AT);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "maybe")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run with invalid ingest env");
    assert!(
        output.status.success() || output.status.code() == Some(1),
        "{}",
        format_output(&output)
    );
    let combined = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        combined.contains("BOB_HIGHLIGHTS_INGEST_ON_CREATE")
            || combined.contains("maybe"),
        "invalid kill switch must surface: {combined}"
    );
    assert!(
        !vault.join("xlib/blogs/symphony_spec.pdf").exists(),
        "invalid env must not write to xlib/"
    );
    assert!(!vault.join("lib/blogs/symphony_spec.pdf").exists());
}

#[test]
fn ref_jobs_run_queues_when_maintenance_lock_is_held() {
    let temp = TempDir::new("bob-cli-ref-jobs-ingest-lock");
    let vault = seed_jobs_git_vault(&temp);
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path(), 0);
    seed_pending(&temp, &vault, "20261007T143012-aaaaaa", FIXED_CREATED_AT);
    let lock = temp.path().join("bob_sync.lock");
    let held = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock)
        .expect("open shared lock");
    {
        use fs2::FileExt;
        held.lock_exclusive().expect("hold shared lock");
    }

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", &lock)
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run with lock held");
    drop(held);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "✓ clipped example.com/post → xlib/blogs/symphony_spec.pdf (queued:"
        ) && report.contains("ok 1 clipped"),
        "{report}"
    );
    assert!(vault.join("xlib/blogs/symphony_spec.pdf").is_file());
    assert!(!vault.join("lib/blogs/symphony_spec.pdf").exists());
    let done = done_contents(&temp);
    assert!(
        done.contains("\"intake\":\"queued\"")
            && done.contains("xlib/blogs/symphony_spec.pdf"),
        "{done}"
    );
}

#[test]
fn ref_jobs_old_created_records_still_render_as_clipped() {
    let temp = TempDir::new("bob-cli-ref-jobs-old-created");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let now = chrono::Local::now()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let done_path = state_dir(&temp).join("bob-cli/ref/jobs/done.jsonl");
    fs::create_dir_all(done_path.parent().expect("parent"))
        .expect("create spool");
    fs::write(
        &done_path,
        format!(
            "{{\"schema_version\":1,\"id\":\"legacy-1\",\"url\":\"https://example.com/legacy\",\"cleaned_url\":\"https://example.com/legacy\",\"display\":\"example.com/legacy\",\"outcome\":\"created\",\"pdf\":\"xlib/blogs/legacy.pdf\",\"created_at\":\"{now}\",\"finished_at\":\"{now}\"}}\n"
        ),
    )
    .expect("seed old done record");

    let output = jobs_command(&temp, &vault, &[])
        .output()
        .expect("list old created record");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("1 clipped")
            && report.contains("example.com/legacy")
            && report.contains("xlib/blogs/legacy.pdf")
            && report.contains("bob-ref-intake timer"),
        "{report}"
    );
    let parsed: serde_json::Value = serde_json::from_str(&stdout(
        &jobs_command(&temp, &vault, &["-f", "json"])
            .output()
            .expect("json list"),
    ))
    .expect("parse json");
    assert_eq!(parsed["summary"]["clipped"], 1);
    assert_eq!(parsed["summary"]["ingested"], 0);
    assert!(parsed["jobs"][0].get("intake").is_none());
}

/// A producer retry against a filed two-reading family resolves through the
/// real worker without minting a reading: the job reports already-in-library,
/// the adapter never runs, and no `__vN` file appears anywhere in the vault.
#[test]
fn ref_jobs_run_filed_family_never_mints_reread() {
    let temp = TempDir::new("bob-cli-ref-jobs-filed-family");
    let vault = temp.path().join("vault");
    let note_dir = vault.join("ref/papers");
    std::fs::create_dir_all(&note_dir).expect("create ref dir");
    std::fs::write(
        note_dir.join("post.md"),
        "---\ntitle: Post\nsource_url: https://example.com/post\nsource_pdf: lib/papers/post.pdf\n---\n\n# Post\n",
    )
    .expect("write v1 ref note");
    std::fs::write(
        note_dir.join("post__v2.md"),
        "---\ntitle: Post\nsource_url: https://example.com/post\nsource_pdf: lib/papers/post__v2.pdf\nearlier:\n  - \"[[ref/papers/post|v1 · 2026-10-01]]\"\n---\n\n# Post\n",
    )
    .expect("write v2 ref note");
    seed_pending(&temp, &vault, "20261007T143012-nomint", FIXED_CREATED_AT);
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path(), 0);
    let mut before = Vec::new();
    collect_v2_names(&vault, &mut before);

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .output()
        .expect("run bob ref jobs run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("already in library"),
        "a filed family must resolve without clipping:\n{}",
        format_output(&output)
    );
    let done = done_contents(&temp);
    assert!(
        done.contains("already_in_library") || done.contains("in_library"),
        "{done}"
    );
    assert!(
        !fake.called(),
        "a filed family must never reach the adapter"
    );
    let mut after = Vec::new();
    collect_v2_names(&vault, &mut after);
    assert_eq!(
        after, before,
        "no new __vN reading may appear without an explicit reread"
    );
}

#[test]
fn ref_jobs_run_files_a_youtube_video_through_the_dossier_and_ignores_listen() {
    let temp = TempDir::new("bob-cli-ref-jobs-youtube");
    let vault = seed_jobs_git_vault(&temp);
    let youtube = FakeYoutube::new(&temp);
    let adapter = FakeClip::new(&temp, "fake");
    let render = temp.path().join("render");
    fs::create_dir_all(&render).expect("create render dir");
    let source = render.join("source.html");
    fs::write(
        &source,
        format!(
            "<!doctype html><html><body><article><h1>{SHORT_CLEAN_TITLE}</h1>\
             <p><a href=\"{SHORT_CANONICAL}\">Watch</a></p></article></body></html>"
        ),
    )
    .expect("write youtube source view");
    let response = serde_json::json!({
        "protocol": 1,
        "ok": true,
        "op": "render",
        "pdf_bytes": 2400,
        "source_html": source.to_string_lossy(),
        "images": {"total": 1, "kept": 1, "skipped_small": 0, "failed": 0},
        "warnings": [],
    });
    adapter.respond_render(&serde_json::to_string(&response).expect("JSON"));

    let share_url =
        format!("https://youtube.com/shorts/{SHORT_ID}?si=keep&t=12");
    seed_pending_youtube(
        &temp,
        &vault,
        "20261007T143012-youtube",
        &share_url,
        SHORT_CANONICAL,
        true,
    );

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &adapter.path)
        .env("BOB_TEST_FIXTURE_PDF", adapter.root.join("fixture.pdf"))
        .env("BOB_HIGHLIGHTS_CURL", &youtube.curl)
        .env("FAKE_CURL_ROOT", &youtube.root)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run for YouTube");
    assert_success(&output);

    let note_path = vault.join(format!("ref/videos/{SHORT_STEM}.md"));
    let note = fs::read_to_string(&note_path).expect("read filed youtube note");
    assert!(
        note.contains("ref_type: videos")
            && note.contains(&format!("title: \"{SHORT_CLEAN_TITLE}\""))
            && note.contains("video_format: short")
            && note.contains("duration_seconds: 45")
            && note.contains("shared_at_seconds: 12")
            && !note.contains("#shorts")
            && !note.contains("audio_path:"),
        "youtube ref note:\n{note}"
    );
    assert!(
        vault.join(format!("lib/videos/{SHORT_STEM}.pdf")).is_file(),
        "youtube dossier PDF lands in lib/videos"
    );

    let payload = adapter.rendered_article();
    assert_eq!(payload["kind"], "youtube_video", "{payload}");
    assert_eq!(payload["source_url"], SHORT_CANONICAL, "{payload}");
    assert_eq!(payload["youtube_video"]["video_id"], SHORT_ID, "{payload}");
    assert_eq!(
        payload["youtube_video"]["video_format"], "short",
        "{payload}"
    );

    let video_json_path =
        vault.join(format!(".bob/ref-sources/videos/{SHORT_STEM}/video.json"));
    if video_json_path.exists() {
        let video_json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(&video_json_path).expect("read video.json"),
        )
        .expect("parse video.json");
        assert_eq!(video_json["video_id"], SHORT_ID);
        assert_eq!(video_json["original_title"], SHORT_RAW_TITLE);
    }

    let report = stdout(&output);
    assert!(
        !report.contains("companion audio"),
        "ingest ignores %l on a YouTube video:\n{report}"
    );
    let done = done_contents(&temp);
    assert!(
        done.contains("\"intake\":\"ingested\"")
            && done.contains(&format!("ref/videos/{SHORT_STEM}.md")),
        "{done}"
    );
}

#[test]
fn ref_jobs_run_fails_private_youtube_video_permanently() {
    let temp = TempDir::new("bob-cli-ref-jobs-youtube-private");
    let vault = seed_jobs_git_vault(&temp);
    let youtube = FakeYoutube::new(&temp);
    youtube.serve_oembed(LONG_ID, 404, "");
    youtube.serve_shorts(LONG_ID, 404, "");
    youtube.serve_watch(LONG_ID, 404, "");
    let adapter = FakeClip::new(&temp, "fake");
    seed_pending_youtube(
        &temp,
        &vault,
        "20261007T143012-ytfail",
        LONG_CANONICAL,
        LONG_CANONICAL,
        false,
    );

    let output = jobs_command(&temp, &vault, &["run"])
        .env("BOB_WEB_CLIP_ADAPTER", &adapter.path)
        .env("BOB_TEST_FIXTURE_PDF", adapter.root.join("fixture.pdf"))
        .env("BOB_HIGHLIGHTS_CURL", &youtube.curl)
        .env("FAKE_CURL_ROOT", &youtube.root)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .output()
        .expect("run bob ref jobs run for unavailable YouTube video");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok 1 fell back")
            && report.contains("unsupported_content"),
        "{report}"
    );
    let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
        .expect("read fallback target");
    assert!(
        inbox.contains("⚠️ Clip failed (unsupported_content)")
            && inbox.contains(LONG_CANONICAL),
        "{inbox}"
    );
    assert!(!adapter.render_called());
}

/// Every file under `dir` whose name carries a `__v` reading suffix.
fn collect_v2_names(dir: &std::path::Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_v2_names(&path, out);
        } else if let Some(name) =
            path.file_name().and_then(|name| name.to_str())
            && name.contains("__v")
        {
            out.push(path.display().to_string());
        }
    }
}
