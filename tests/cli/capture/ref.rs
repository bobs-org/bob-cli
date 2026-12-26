//! Reference items: bare links refuse without a named parent.
//!
//! Routing is on by default (`bob_command()` points at a missing config
//! file, which gives the defaults): a lone bare URL refuses with
//! `ref_parent_required`, and no job is staged or written.
//! Every test isolates `XDG_STATE_HOME`, so the spool is inspectable.

use crate::highlights::fake_clip::{failure_response, FakeClip};
use crate::support::*;
use fs2::FileExt;
use sha2::Digest;
use std::collections::BTreeSet;
use std::fs;
use std::time::{Duration, Instant};

const NOW: &str = "2026-10-07 13:40:00";
const ARTICLE_URL: &str = "https://example.com/post";
const ARXIV_PDF_URL: &str = "https://arxiv.org/pdf/2609.12039";
/// The queued fallback line carries the draft's birth minute: the worker
/// writes it verbatim, and its `created` is the capture date.
const TASK_LINE: &str = "- [ ] #task https://example.com/post \
     [created_at:: 2026-10-07T13:40] [created::2026-10-07]";

fn state_dir(temp: &TempDir) -> std::path::PathBuf {
    temp.path().join("state")
}

fn pending_dir(temp: &TempDir) -> std::path::PathBuf {
    state_dir(temp).join("bob-cli/ref/jobs/pending")
}

fn pending_files(temp: &TempDir) -> Vec<std::path::PathBuf> {
    fs::read_dir(pending_dir(temp))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension().is_some_and(|ext| ext == "json")
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Pending plus running jobs: the kick test's worker may claim the job
/// before the test looks, and the slow adapter holds it in `running/`.
fn queued_files(temp: &TempDir) -> Vec<std::path::PathBuf> {
    let mut files = pending_files(temp);
    if let Ok(entries) =
        fs::read_dir(state_dir(temp).join("bob-cli/ref/jobs/running"))
    {
        files.extend(
            entries.flatten().map(|entry| entry.path()).filter(|path| {
                path.extension().is_some_and(|ext| ext == "json")
            }),
        );
    }
    files
}

/// Pending plus running job identities. A claimed job may briefly be
/// present in both directories, so physical paths are not queue entries.
fn queued_job_ids(temp: &TempDir) -> BTreeSet<String> {
    queued_files(temp)
        .into_iter()
        .filter_map(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .collect()
}

/// Wait until a kicked worker has settled every job and released the lock it
/// holds for its whole pass. Until then it can write into the test's
/// directory, even after the test has removed it.
fn wait_for_worker(temp: &TempDir) {
    let lock_path = state_dir(temp).join("bob-cli/ref/jobs/worker.lock");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let finished = queued_files(temp).is_empty()
            && fs::File::open(&lock_path)
                .is_ok_and(|lock| lock.try_lock_exclusive().is_ok());
        if finished {
            return;
        }
        assert!(Instant::now() < deadline, "kicked worker never finished");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn capture(
    temp: &TempDir,
    vault: &std::path::Path,
    args: &[&str],
) -> std::process::Command {
    let mut command = bob_command();
    // Deterministic clipboard for `--clip` cases: the shared builder
    // scrubs the session display, so `--clip` would otherwise have no
    // source and the gate would depend on the session.
    let clipboard = temp.path().join("clipboard-stub");
    write_executable(&clipboard, "#!/bin/sh\nprintf 'stub clipboard\\n'\n");
    command.env("BOB_CLIPBOARD_CMD", &clipboard);
    command.env("XDG_STATE_HOME", state_dir(temp));
    command.env("BOB_NOW", NOW);
    command.arg("capture").arg("-b").arg(vault);
    for arg in args {
        command.arg(arg);
    }
    command
}

fn parse_json(output: &std::process::Output) -> serde_json::Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("stdout should be JSON: {error}\n{}", format_output(output))
    })
}

fn write_article_curl(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("fake-curl.sh");
    let script = "#!/bin/sh\ndest=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then dest=\"$arg\"; fi\n  prev=\"$arg\"\n  url=\"$arg\"\ndone\ncase \"$url\" in\n  *\"example.com\"*)\n    printf '<html><body>article</body></html>' > \"$dest\"\n    printf '200\\ntext/html; charset=utf-8\\n\\n'\n    ;;\n  *)\n    printf '404\\ntext/html\\n\\n'\n    ;;\nesac\n";
    write_executable(&path, script);
    path
}

/// Fake `sase listen render` for capture-queued listen jobs.
///
/// The launcher is SASE-only (`highlights_ref::listen`): a raw script path
/// is rejected before the worker runs. `PATH` must scope to the returned
/// bin dir. `FAKE_LISTEN_EXIT` overrides the exit code.
fn setup_fake_listen_sase(temp: &TempDir) -> (std::path::PathBuf, String) {
    let bin = temp.path().join("fake-sase-bin");
    fs::create_dir_all(&bin).expect("create fake sase bin");
    let log = temp.path().join("listen.log");
    write_executable(
        &bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
if [ "$1" != "listen" ] || [ "$2" != "render" ]; then
  echo "bad-launcher:$1:$2" >> "$FAKE_LISTEN_LOG"
  exit 99
fi
shift 2
for arg in "$@"; do
  case "$arg" in
    *.mp3)
      if [ -z "$FAKE_LISTEN_NO_AUDIO" ]; then
        printf 'ID3 fake companion audio' > "$arg"
      fi
      ;;
  esac
done
exit "${FAKE_LISTEN_EXIT:-0}"
"#,
    );
    (log, path_with_prefix(&bin))
}

fn listen_command() -> &'static str {
    "sase listen render {target} -o {audio}"
}

#[test]
fn capture_lone_url_refuses_without_a_parent() {
    let temp = TempDir::new("bob-cli-capture-ref-lone");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    // A bare queued URL refuses the whole batch with the fixed payload.
    for dry in [true, false] {
        let mut args = vec!["-f", "json"];
        if dry {
            args.push("-d");
        }
        args.push(ARTICLE_URL);
        let before: Vec<String> = fs::read_dir(&vault)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        let output = capture(&temp, &vault, &args)
            .output()
            .expect("run lone-URL capture");
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let json = parse_json(&output);
        assert_eq!(json["ok"], false, "{json}");
        assert_eq!(json["code"], "ref_parent_required", "{json}");
        assert!(
            json["error"]
                .as_str()
                .unwrap_or_default()
                .contains("example.com/post would become a reference"),
            "{json}"
        );
        let items = json["ref_parent_required"]["items"]
            .as_array()
            .expect("refusing items");
        assert_eq!(items.len(), 1, "{json}");
        assert_eq!(items[0]["item"], 1, "{json}");
        assert_eq!(items[0]["url"], ARTICLE_URL, "{json}");
        assert_eq!(items[0]["display"], "example.com/post", "{json}");
        assert_eq!(items[0]["verdict"], "not_found", "{json}");
        assert_eq!(items[0]["line"], 1, "{json}");
        assert_eq!(items[0]["insert_at"], ARTICLE_URL.len(), "{json}");
        // No job staged and the vault is byte-identical.
        assert!(pending_files(&temp).is_empty(), "{json}");
        let after: Vec<String> = fs::read_dir(&vault)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(before, after, "vault must stay byte-identical");
        assert!(!vault.join("mac_inbox.md").exists(), "no inbox write");
    }

    // Splicing ` @<route>` at the reported offset queues the same batch.
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output = capture(&temp, &vault, &["-d", "-f", "json", ARTICLE_URL])
        .output()
        .expect("run refusing capture for splice");
    let json = parse_json(&output);
    let insert_at = json["ref_parent_required"]["items"][0]["insert_at"]
        .as_u64()
        .expect("insert_at offset") as usize;
    let mut fixed = ARTICLE_URL.to_string();
    fixed.insert_str(insert_at, " @sase");
    let output = capture(&temp, &vault, &["-d", "-f", "json", fixed.as_str()])
        .output()
        .expect("run spliced capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    assert_eq!(json["placement"], "queued", "{json}");
    assert_eq!(json["ref"]["parent"]["route"], "sase", "{json}");
    assert_eq!(json["ref"]["parent"]["source"], "explicit", "{json}");
}

#[test]
fn capture_dry_run_matches_real_apart_from_dry_run_and_job() {
    let temp = TempDir::new("bob-cli-capture-ref-dry");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");

    let routed = format!("{ARTICLE_URL} @sase");
    let dry = capture(&temp, &vault, &["-d", "-f", "json", routed.as_str()])
        .output()
        .expect("run dry-run capture");
    assert_success(&dry);
    let mut dry_json = parse_json(&dry);
    assert_eq!(dry_json["dry_run"], true);
    assert!(dry_json["ref"].get("job").is_none(), "{dry_json}");
    // The dry run staged nothing: the state tree stays absent.
    assert!(!state_dir(&temp).join("bob-cli").exists());

    let real = capture(&temp, &vault, &["-f", "json", routed.as_str()])
        .output()
        .expect("run real capture");
    assert_success(&real);
    let mut real_json = parse_json(&real);

    // A real run's output equals the dry run's apart from `dry_run` and `job`.
    dry_json["dry_run"] = serde_json::json!(false);
    dry_json["ref"]["job"] = real_json["ref"]["job"].clone();
    real_json["ref"]["job"]["id"] = dry_json["ref"]["job"]["id"].clone();
    assert_eq!(dry_json, real_json);
}

#[test]
fn capture_dry_run_and_parse_never_touch_the_network_or_spool() {
    let temp = TempDir::new("bob-cli-capture-ref-offline");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let marker = temp.path().join("network-called");
    let sentinel = temp.path().join("sentinel.sh");
    write_executable(
        &sentinel,
        &format!(
            "#!/bin/sh\necho called >> {}\nexit 1\n",
            shell_single_quote(path_str(&marker))
        ),
    );

    let dry = capture(&temp, &vault, &["-d", "-f", "json", ARTICLE_URL])
        .env("BOB_HIGHLIGHTS_CURL", &sentinel)
        .env("BOB_WEB_CLIP_ADAPTER", &sentinel)
        .output()
        .expect("run dry-run capture");
    assert_eq!(dry.status.code(), Some(2), "{}", format_output(&dry));
    assert_eq!(parse_json(&dry)["code"], "ref_parent_required");
    assert!(!marker.exists(), "refusal must stay offline");
    assert!(
        !state_dir(&temp).join("bob-cli").exists(),
        "no spool on refusal"
    );

    let parsed = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(ARTICLE_URL)
        .env("BOB_HIGHLIGHTS_CURL", &sentinel)
        .env("BOB_WEB_CLIP_ADAPTER", &sentinel)
        .output()
        .expect("run capture-parse");
    assert_success(&parsed);
    assert!(!marker.exists(), "capture-parse must stay offline");
    assert!(!state_dir(&temp).join("bob-cli").exists(), "no spool touch");
}

#[test]
fn capture_bracketed_url_refuses_without_a_parent() {
    let temp = TempDir::new("bob-cli-capture-ref-brackets");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    let output = capture(
        &temp,
        &vault,
        &["-d", "-f", "json", "<https://example.com/post>"],
    )
    .output()
    .expect("run bracketed-URL capture");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["code"], "ref_parent_required", "{json}");
    let items = json["ref_parent_required"]["items"]
        .as_array()
        .expect("items");
    assert_eq!(items.len(), 1, "{json}");
    assert_eq!(items[0]["url"], ARTICLE_URL, "{json}");
    assert_eq!(items[0]["display"], "example.com/post", "{json}");
    assert!(pending_files(&temp).is_empty(), "{json}");
}

#[test]
fn capture_url_with_markers_or_flags_stays_a_task() {
    let temp = TempDir::new("bob-cli-capture-ref-optouts");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    // Each natural opt-out keeps the item a task, exactly as before.
    // A single `URL @route`, a plain `@@route`, and a bare `-r` now claim
    // references instead.
    let drafts = [
        vec!["https://example.com/post read later"],
        vec!["https://example.com/post %s1"],
    ];
    for draft in &drafts {
        let mut args = vec!["-d", "-f", "json"];
        args.extend(draft.iter());
        let output = capture(&temp, &vault, &args)
            .output()
            .expect("run opt-out capture");
        assert_success(&output);
        let json = parse_json(&output);
        assert_eq!(json["kind"], "task", "draft {draft:?}:\n{json}");
        assert!(json.get("ref").is_none(), "draft {draft:?}:\n{json}");
    }
    let child = "https://example.com/post\n- a detail";
    let output = capture(&temp, &vault, &["-d", "-f", "json", child])
        .output()
        .expect("run child-line capture");
    assert_success(&output);
    assert_eq!(parse_json(&output)["kind"], "task");

    // A bare `-r` now claims an explicit-parent reference; `-c` still
    // keeps the item a task.
    let output =
        capture(&temp, &vault, &["-d", "-f", "json", "-c", ARTICLE_URL])
            .output()
            .expect("run forced-flag capture");
    assert_success(&output);
    assert_eq!(parse_json(&output)["kind"], "task");
    write_file(
        &vault.join("notes.md"),
        "# Notes\n- [ ] #task existing ^test-id\n  - SEC\n\n## Sec\n",
    );
    let task_line = "- [ ] #task existing ^test-id";
    let task_ref = format!(
        "2:{}",
        &hex::encode(sha2::Sha256::digest(task_line.trim_end().as_bytes()))
            [..8]
    );
    // `-s` forces a section bullet, the other declared options force task
    // placement; the option-looking `-S` body uses `--` as its text boundary.
    // All keep the item out of ref claiming (no `ref` object, never `ref` kind).
    let flag_sets: Vec<Vec<String>> = vec![
        vec!["-r", "notes", "-s", "Sec"],
        vec!["-r", "notes", "-t", "test-id"],
        vec!["-r", "notes", "-t", "test-id", "--", "-S", "SEC"],
        vec!["-r", "notes", "--task-ref", &task_ref],
    ]
    .into_iter()
    .map(|flags| flags.into_iter().map(str::to_string).collect())
    .collect();
    for flag in &flag_sets {
        let mut args = vec!["-d", "-f", "json"];
        args.extend(flag.iter().map(String::as_str));
        args.push(ARTICLE_URL);
        let output = capture(&temp, &vault, &args)
            .output()
            .expect("run forced-flag capture");
        assert_success(&output);
        let json = parse_json(&output);
        assert_ne!(json["kind"], "ref", "flags {flag:?}:\n{json}");
        assert!(
            json.get("ref").is_none() || json["ref"].is_null(),
            "flags {flag:?}:\n{json}"
        );
    }
}

#[test]
fn capture_inline_global_routes_refs_and_rejects_parent_id_forms() {
    let temp = TempDir::new("bob-cli-capture-ref-inline-global");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(
        &vault.join("groceries.md"),
        "---\ntype: [[area]]\n---\n\n# Groceries\n\n- [ ] #task existing ^abc\n",
    );

    // A plain `@@groceries` routes the default ref globally (source
    // `global`); the first item stays a task.
    let mut command = capture(&temp, &vault, &["-d", "-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "Buy milk @@groceries\n\nhttps://example.com/post",
    );
    assert_success(&output);
    let json = parse_json(&output);
    let captures = json["captures"].as_array().expect("captures array");
    assert_eq!(captures.len(), 2);
    assert_eq!(captures[0]["kind"], "task", "{json}");
    assert_eq!(captures[1]["kind"], "ref", "{json}");
    assert_eq!(captures[1]["ref"]["parent"]["route"], "groceries", "{json}");
    assert_eq!(captures[1]["ref"]["parent"]["source"], "global", "{json}");

    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("Buy milk @@groceries\n\nhttps://example.com/post")
        .output()
        .expect("run inline-global capture-parse");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
    let items = json["items"].as_array().expect("items array");
    assert_eq!(items.len(), 2);
    assert_eq!(items[1]["mode"], "ref", "{json}");
    assert_eq!(items[1]["ref_parent"]["token"], "groceries", "{json}");
    assert_eq!(items[1]["ref_parent"]["source"], "global", "{json}");

    // A global parent-task selector is rejected as an invalid place
    // instead of changing how the URL is classified.
    let mut command = capture(&temp, &vault, &["-d", "-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "Buy milk @@groceries+abc\n\nhttps://example.com/post",
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stdout(&output).contains(
            "`@@` declares a draft-wide route and takes no place; put it on the item: `@groceries#sec`"
        ),
        "{}",
        format_output(&output)
    );
}

#[test]
fn capture_excluded_and_corporate_hosts_stay_tasks() {
    let temp = TempDir::new("bob-cli-capture-ref-hosts");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    for url in ["https://github.com/org/repo", "http://go/x"] {
        let output = capture(&temp, &vault, &["-d", "-f", "json", url])
            .output()
            .expect("run host capture");
        assert_success(&output);
        let json = parse_json(&output);
        assert_eq!(json["kind"], "task", "url {url}:\n{json}");
    }
}

#[test]
fn capture_spotify_episode_queues_a_podcast_ref_and_shows_stay_tasks() {
    let temp = TempDir::new("bob-cli-capture-ref-spotify");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let canonical = "https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC";
    let shared =
        "https://open.spotify.com/intl-de/episode/4UgVFWty2I8hGAgSvT7pjC?si=wMZ6dnubS8ib7JhCQ-6vLQ&t=95";

    // A bare episode refuses; the routed form keeps the podcast hint.
    let output = capture(&temp, &vault, &["-d", "-f", "json", shared])
        .output()
        .expect("run bare episode capture");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(parse_json(&output)["code"], "ref_parent_required");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let routed = format!("{shared} @sase");
    let output = capture(&temp, &vault, &["-d", "-f", "json", routed.as_str()])
        .output()
        .expect("run episode capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    let reference = &json["ref"];
    assert_eq!(reference["url"], shared);
    assert_eq!(reference["cleaned_url"], canonical);
    assert_eq!(reference["dedupe_key"], canonical);
    assert_eq!(
        reference["display"],
        "open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC"
    );
    assert_eq!(reference["route_hint"], "podcast");

    // Shows, music, and non-entity Spotify paths stay ordinary items.
    for url in [
        "https://open.spotify.com/show/2MAi0BvDc6GTFvKFPXnkCL",
        "https://open.spotify.com/track/4UgVFWty2I8hGAgSvT7pjC",
        "https://open.spotify.com/search/podcasts",
    ] {
        let output = capture(&temp, &vault, &["-d", "-f", "json", url])
            .output()
            .expect("run non-episode capture");
        assert_success(&output);
        let json = parse_json(&output);
        assert_eq!(json["kind"], "task", "url {url}:\n{json}");
    }

    // A legacy ref recorded with share tokens is the same episode.
    write_file(
        &vault.join("ref/blogs/4ugvfwty2i8hgagsvt7pjc.md"),
        "---\ntitle: Software factories\nstatus: ready\nsource_url: \"https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC?si=wMZ6dnubS8ib7JhCQ-6vLQ&sci=spotify%3Acard-config%3A2A4FnHWC7nYa7BcALmtBOK\"\nsource_pdf: lib/blogs/4ugvfwty2i8hgagsvt7pjc.pdf\n---\n\n- [ ] ^ref\n",
    );
    let output = capture(&temp, &vault, &["-d", "-f", "json", canonical])
        .output()
        .expect("run known-episode capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["placement"], "unchanged", "{json}");
    assert_eq!(json["ref"]["library"]["verdict"], "in_library");
    assert_eq!(
        json["relative_target"],
        "ref/blogs/4ugvfwty2i8hgagsvt7pjc.md"
    );
}

#[test]
fn capture_youtube_video_routes_synchronously_with_offset_and_listen_hint() {
    let temp = TempDir::new("bob-cli-capture-ref-youtube");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let id = "CikQoscoTsQ";
    let shared = format!("https://youtu.be/{id}?si=share&t=83s");
    let canonical = format!("https://www.youtube.com/watch?v={id}");

    let bare = capture(&temp, &vault, &["-d", "-f", "json", &shared])
        .output()
        .expect("run bare YouTube capture");
    assert_eq!(bare.status.code(), Some(2), "{}", format_output(&bare));
    assert_eq!(parse_json(&bare)["code"], "ref_parent_required");

    let draft = format!("{shared} %l @sase");
    let output = capture(&temp, &vault, &["-d", "-f", "json", &draft])
        .output()
        .expect("dry-run YouTube capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    assert_eq!(json["placement"], "queued", "{json}");
    assert_eq!(json["ref"]["url"], shared, "{json}");
    assert_eq!(json["ref"]["cleaned_url"], canonical, "{json}");
    assert_eq!(json["ref"]["dedupe_key"], canonical, "{json}");
    assert_eq!(json["ref"]["route_hint"], "video", "{json}");
    assert_eq!(json["ref"]["listen"], true, "{json}");
    assert_eq!(
        json["ref"]["listen_hint"],
        "YouTube videos play on YouTube · %l ignored",
        "{json}"
    );
    assert!(pending_files(&temp).is_empty(), "dry runs enqueue nothing");

    let prose = format!("watch this later {shared}");
    let output = capture(&temp, &vault, &["-d", "-f", "json", &prose])
        .output()
        .expect("run prose plus YouTube URL capture");
    assert_success(&output);
    assert_eq!(parse_json(&output)["kind"], "task");

    for url in [
        "https://youtube.com/@creator",
        "https://youtube.com/clip/xyz",
        "https://youtube.com/playlist?list=PLx",
        "https://music.youtube.com/watch?v=CikQoscoTsQ",
    ] {
        let output = capture(&temp, &vault, &["-d", "-f", "json", url])
            .output()
            .expect("run unsupported YouTube capture");
        assert_success(&output);
        assert_eq!(parse_json(&output)["kind"], "task", "{url}");
    }

    let excluded = temp.path().join("exclude-youtu-be.yml");
    write_file(
        &excluded,
        "highlights:\n  url_routing:\n    exclude_hosts: [youtu.be]\n",
    );
    let output = capture(&temp, &vault, &["-d", "-f", "json", &shared])
        .env("BOB_CONFIG_FILE", &excluded)
        .output()
        .expect("run explicitly excluded YouTube host capture");
    assert_success(&output);
    assert_eq!(parse_json(&output)["kind"], "task");

    write_file(
        &vault.join("ref/videos/already-filed.md"),
        &format!(
            "---\ntitle: Filed Video\nstatus: ready\nsource_url: {canonical}\nsource_pdf: lib/videos/already-filed.pdf\n---\n\n- [ ] ^ref\n"
        ),
    );
    let moment = format!("https://youtube.com/watch?v={id}&t=83s @sase");
    let output = capture(&temp, &vault, &[&moment])
        .output()
        .expect("run already-filed YouTube moment capture");
    assert_success(&output);
    assert!(
        stdout(&output).contains(&format!("[1:23]({canonical}&t=83s)")),
        "human output should offer the moment link:\n{}",
        format_output(&output)
    );
}

const AUDIBLE_CANONICAL: &str = "https://www.audible.com/pd/1250834384";

#[test]
fn capture_audible_book_dry_run_shows_audiobook_route_hint() {
    let temp = TempDir::new("bob-cli-capture-ref-audible");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    let output =
        capture(&temp, &vault, &["-d", "-f", "json", AUDIBLE_CANONICAL])
            .output()
            .expect("run bare book capture");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(parse_json(&output)["code"], "ref_parent_required");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let routed = format!("{AUDIBLE_CANONICAL} @sase");
    let output = capture(&temp, &vault, &["-d", "-f", "json", routed.as_str()])
        .output()
        .expect("run book capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    assert_eq!(json["placement"], "queued", "{json}");
    assert_eq!(json["ref"]["cleaned_url"], AUDIBLE_CANONICAL, "{json}");
    assert_eq!(json["ref"]["dedupe_key"], AUDIBLE_CANONICAL, "{json}");
    assert_eq!(json["ref"]["route_hint"], "audiobook", "{json}");
    assert!(json["ref"].get("job").is_none(), "{json}");
    assert!(pending_files(&temp).is_empty(), "dry runs enqueue nothing");
}

#[test]
fn capture_audible_percent_listen_is_a_hint_and_plans_without_listen() {
    let temp = TempDir::new("bob-cli-capture-ref-audible-listen");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let hint = "Audible books are already audio · %l ignored · listen in the Audible app";
    let bare = format!("{AUDIBLE_CANONICAL} %l");
    let bare_out = capture(&temp, &vault, &["-d", "-f", "json", &bare])
        .output()
        .expect("bare percent-listen refuses");
    assert_eq!(
        bare_out.status.code(),
        Some(2),
        "{}",
        format_output(&bare_out)
    );
    assert_eq!(parse_json(&bare_out)["code"], "ref_parent_required");
    let draft = format!("{AUDIBLE_CANONICAL} %l @sase");

    let output = capture(&temp, &vault, &["-d", "-f", "json", &draft])
        .output()
        .expect("dry-run book percent-listen");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    assert_eq!(json["placement"], "queued", "{json}");
    assert_eq!(json["ref"]["listen"], true, "{json}");
    assert_eq!(json["ref"]["listen_hint"], hint, "{json}");
    assert_eq!(json["ref"]["route_hint"], "audiobook", "{json}");
    assert!(json["ref"].get("job").is_none(), "{json}");
    assert!(pending_files(&temp).is_empty(), "dry runs enqueue nothing");

    let output = capture(&temp, &vault, &["-f", "json", &draft])
        .env("BOB_REF_JOBS_KICK", "off")
        .output()
        .expect("submit book percent-listen");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    assert_eq!(json["placement"], "queued", "{json}");
    assert_eq!(json["ref"]["listen"], true, "{json}");
    assert_eq!(json["ref"]["listen_hint"], hint, "{json}");
    let jobs = pending_files(&temp);
    assert_eq!(jobs.len(), 1, "{json}");
    let job: serde_json::Value =
        serde_json::from_slice(&fs::read(&jobs[0]).expect("read queued job"))
            .expect("job JSON");
    assert!(
        job.get("listen").is_none() || job["listen"] == false,
        "the job is planned without listen: {job}"
    );
    assert_eq!(job["url"], AUDIBLE_CANONICAL, "{job}");
    assert_eq!(job["cleaned_url"], AUDIBLE_CANONICAL, "{job}");
    assert_eq!(job["route_hint"], "audiobook", "{job}");
}

#[test]
fn capture_spotify_percent_listen_is_a_hint_and_plans_without_listen() {
    let temp = TempDir::new("bob-cli-capture-ref-spotify-listen");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let canonical = "https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC";
    let hint = format!(
        "Spotify episodes are already audio · %l ignored · to bind your own audio run: bob ref create {canonical} --audio FILE"
    );
    let bare = format!("{canonical} %l");
    let bare_out = capture(&temp, &vault, &["-d", "-f", "json", &bare])
        .output()
        .expect("bare percent-listen refuses");
    assert_eq!(
        bare_out.status.code(),
        Some(2),
        "{}",
        format_output(&bare_out)
    );
    assert_eq!(parse_json(&bare_out)["code"], "ref_parent_required");
    let draft = format!("{canonical} %l @sase");

    let output = capture(&temp, &vault, &["-d", "-f", "json", &draft])
        .output()
        .expect("dry-run episode percent-listen");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    assert_eq!(json["placement"], "queued", "{json}");
    assert_eq!(json["ref"]["listen"], true, "{json}");
    assert_eq!(json["ref"]["listen_hint"], hint, "{json}");
    assert_eq!(json["ref"]["route_hint"], "podcast", "{json}");
    assert!(json["ref"].get("job").is_none(), "{json}");
    assert!(pending_files(&temp).is_empty(), "dry runs enqueue nothing");

    let output = capture(&temp, &vault, &["-f", "json", &draft])
        .env("BOB_REF_JOBS_KICK", "off")
        .output()
        .expect("submit episode percent-listen");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    assert_eq!(json["placement"], "queued", "{json}");
    assert_eq!(json["ref"]["listen"], true, "{json}");
    assert_eq!(json["ref"]["listen_hint"], hint, "{json}");
    let jobs = pending_files(&temp);
    assert_eq!(jobs.len(), 1, "{json}");
    let job: serde_json::Value =
        serde_json::from_slice(&fs::read(&jobs[0]).expect("read queued job"))
            .expect("job JSON");
    assert!(
        job.get("listen").is_none() || job["listen"] == false,
        "the job is planned without listen: {job}"
    );
    assert_eq!(job["url"], canonical, "{job}");
    assert_eq!(job["cleaned_url"], canonical, "{job}");
    assert_eq!(job["route_hint"], "podcast", "{job}");
}

#[test]
fn capture_config_off_and_invalid_config_keep_tasks() {
    let temp = TempDir::new("bob-cli-capture-ref-config");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    let off = temp.path().join("off.yml");
    write_file(&off, "highlights:\n  url_routing:\n    capture: false\n");
    let output = capture(&temp, &vault, &["-d", "-f", "json", ARTICLE_URL])
        .env("BOB_CONFIG_FILE", &off)
        .output()
        .expect("run config-off capture");
    assert_success(&output);
    assert_eq!(parse_json(&output)["kind"], "task");

    let bad = temp.path().join("bad.yml");
    write_file(&bad, "highlights:\n  url_routing: [broken\n");
    let output = capture(&temp, &vault, &["-d", "-f", "json", ARTICLE_URL])
        .env("BOB_CONFIG_FILE", &bad)
        .output()
        .expect("run invalid-config capture");
    assert_success(&output);
    assert_eq!(parse_json(&output)["kind"], "task");
    let diagnostic = stderr(&output);
    let expected = format!(
        "bob capture: warning: URL routing is off: parse {}:",
        bad.display()
    );
    assert!(
        diagnostic.contains(&expected),
        "expected full warning line {expected:?}:\n{}",
        format_output(&output)
    );
    assert!(
        !diagnostic.contains("Invalid(") && !diagnostic.contains("Read("),
        "warning must use Display, not Debug:\n{}",
        format_output(&output)
    );
}

#[test]
fn capture_url_list_refuses_without_parents() {
    let temp = TempDir::new("bob-cli-capture-ref-list");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");

    let mut command = capture(&temp, &vault, &["-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "https://example.com/1\nhttps://example.com/2",
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["code"], "ref_parent_required", "{json}");
    let items = json["ref_parent_required"]["items"]
        .as_array()
        .expect("items");
    assert_eq!(items.len(), 2, "{json}");
    assert_eq!(items[0]["item"], 1, "{json}");
    assert_eq!(items[1]["item"], 2, "{json}");
    assert_eq!(items[0]["insert_at"], 21, "{json}");
    assert_eq!(items[1]["insert_at"], 43, "{json}");
    assert!(pending_files(&temp).is_empty(), "{json}");
    assert!(!vault.join("mac_inbox.md").exists(), "no write on refusal");

    // A draft-wide `@@route` files every refusing item.
    let mut command = capture(&temp, &vault, &["-d", "-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "@@sase\nhttps://example.com/1\nhttps://example.com/2",
    );
    assert_success(&output);
    let json = parse_json(&output);
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2, "{json}");
    for item in captures {
        assert_eq!(item["kind"], "ref", "{json}");
        assert_eq!(item["placement"], "queued", "{json}");
        assert_eq!(item["ref"]["parent"]["source"], "global", "{json}");
    }
}

/// Capture `draft` from stdin, as a preview or a real submit.
fn submit(
    temp: &TempDir,
    vault: &std::path::Path,
    draft: &str,
    dry: bool,
) -> std::process::Output {
    let mut command = capture(temp, vault, &["-f", "json"]);
    if dry {
        command.arg("-d");
    }
    run_with_stdin(&mut command, draft)
}

/// The `(item, insert_at)` pairs of a refusal Bob gives both a preview and a
/// real submit of `draft`. Neither may stage a job or touch the vault.
fn refused_items(
    temp: &TempDir,
    vault: &std::path::Path,
    draft: &str,
) -> Vec<(u64, usize)> {
    let before = tree_files(vault);
    let dry = submit(temp, vault, draft, true);
    let real = submit(temp, vault, draft, false);
    assert_eq!(
        dry.status.code(),
        Some(2),
        "{draft:?} {}",
        format_output(&dry)
    );
    assert_eq!(real.status.code(), Some(2), "{draft:?}");
    let json = parse_json(&dry);
    assert_eq!(json, parse_json(&real), "{draft:?}");
    assert_eq!(json["code"], "ref_parent_required", "{draft:?} {json}");
    assert_eq!(tree_files(vault), before, "{draft:?} wrote to the vault");
    assert!(queued_files(temp).is_empty(), "{draft:?} staged a job");
    json["ref_parent_required"]["items"]
        .as_array()
        .expect("refusing items")
        .iter()
        .map(|item| {
            (
                item["item"].as_u64().expect("item number"),
                item["insert_at"].as_u64().expect("insert_at") as usize,
            )
        })
        .collect()
}

/// `(kind, parent route, parent source)` for each capture in a success.
fn captured_parents(
    output: &std::process::Output,
) -> Vec<(String, Option<String>, Option<String>)> {
    assert_success(output);
    let json = parse_json(output);
    let captures = match json["captures"].as_array() {
        Some(captures) => captures.clone(),
        None => vec![json],
    };
    let text = |value: &serde_json::Value| value.as_str().map(str::to_string);
    captures
        .iter()
        .map(|item| {
            let parent = &item["ref"]["parent"];
            (
                text(&item["kind"]).expect("kind"),
                text(&parent["route"]),
                text(&parent["source"]),
            )
        })
        .collect()
}

#[test]
fn capture_url_list_accepts_its_own_insertion_offsets() {
    let temp = TempDir::new("bob-cli-capture-ref-list-round-trip");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&vault.join("books.md"), "---\ntype: [[area]]\n---\n");

    // The exact draft the Mac's File under card reads and edits.
    let bare = "https://example.com/1\nhttps://example.com/2";
    assert_eq!(refused_items(&temp, &vault, bare), [(1, 21), (2, 43)]);
    let mut first = bare.to_string();
    first.insert_str(21, " @sase");
    assert_eq!(refused_items(&temp, &vault, &first), [(2, 49)]);
    let mut second = first.clone();
    second.insert_str(49, " @books");
    assert_eq!(
        second,
        "https://example.com/1 @sase\nhttps://example.com/2 @books"
    );

    let explicit = |route: &str| {
        (
            "ref".to_string(),
            Some(route.to_string()),
            Some("explicit".to_string()),
        )
    };
    let expected = [explicit("sase"), explicit("books")];
    assert_eq!(
        captured_parents(&submit(&temp, &vault, &second, true)),
        expected
    );
    assert!(queued_files(&temp).is_empty(), "a preview stages nothing");
    assert_eq!(
        captured_parents(&submit(&temp, &vault, &second, false)),
        expected
    );
    // The worker stays off here, so both jobs wait with their parents.
    let mut jobs = pending_files(&temp)
        .iter()
        .map(|path| {
            let job: serde_json::Value = serde_json::from_str(
                &fs::read_to_string(path).expect("read job"),
            )
            .expect("job JSON");
            (
                job["url"].as_str().expect("url").to_string(),
                job["parent"].as_str().expect("parent").to_string(),
            )
        })
        .collect::<Vec<_>>();
    jobs.sort();
    assert_eq!(
        jobs,
        [
            ("https://example.com/1".to_string(), "sase".to_string()),
            ("https://example.com/2".to_string(), "books".to_string()),
        ]
    );
}

#[test]
fn capture_url_list_offsets_work_one_by_one_and_all_at_once() {
    let temp = TempDir::new("bob-cli-capture-ref-list-shapes");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&vault.join("books.md"), "---\ntype: [[area]]\n---\n");

    let (one, two) = ("https://example.com/1", "https://example.com/2");
    let excluded = "https://github.com/org/repo";
    // Each draft with its kinds, in order.
    let drafts: [(String, &[&str]); 7] = [
        (format!("{one}\n{two}"), &["ref", "ref"]),
        (format!("{one}\r\n{two}\r\n"), &["ref", "ref"]),
        (
            format!("Café ☕ plan\n\n{one}\n{two}"),
            &["task", "ref", "ref"],
        ),
        (format!("{one}\n{two}\n\nCafé ☕"), &["ref", "ref", "task"]),
        (format!("{excluded}\n{one}\n{two}"), &["task", "ref", "ref"]),
        (format!("{one}\n{excluded}\n{two}"), &["ref", "task", "ref"]),
        (format!("{one} %l\n{two}"), &["ref", "ref"]),
    ];
    for (draft, kinds) in &drafts {
        let queued = kinds.iter().filter(|kind| **kind == "ref").count();
        let offered = refused_items(&temp, &vault, draft);
        assert_eq!(offered.len(), queued, "{draft:?}");

        // One pick at a time: each fixes exactly the item it names, and Bob
        // moves the offsets that are left.
        let mut picked = draft.clone();
        let mut left = offered.clone();
        for route in ["sase", "books"] {
            assert_eq!(refused_items(&temp, &vault, &picked), left);
            let (_, at) = left.remove(0);
            let insertion = format!(" @{route}");
            picked.insert_str(at, &insertion);
            for (_, offset) in &mut left {
                *offset += insertion.len();
            }
        }
        assert!(left.is_empty(), "{draft:?}");

        // One route for every item, highest offset first.
        let mut filled = draft.clone();
        for (_, at) in offered.iter().rev() {
            filled.insert_str(*at, " @sase");
        }

        for (fixed, routes) in
            [(&picked, ["sase", "books"]), (&filled, ["sase", "sase"])]
        {
            let captured =
                captured_parents(&submit(&temp, &vault, fixed, true));
            let found = captured.iter().map(|(kind, ..)| kind.as_str());
            assert_eq!(found.collect::<Vec<_>>(), *kinds, "{fixed:?}");
            let parents = captured
                .iter()
                .filter(|(kind, ..)| kind == "ref")
                .map(|(_, route, source)| {
                    assert_eq!(source.as_deref(), Some("explicit"));
                    route.as_deref().expect("a parent")
                })
                .collect::<Vec<_>>();
            assert_eq!(parents, routes, "{fixed:?}");
        }
    }
    assert!(queued_files(&temp).is_empty(), "previews stage nothing");
}

#[test]
fn a_url_list_row_routed_to_a_notebook_stays_a_notebook_note() {
    let temp = TempDir::new("bob-cli-capture-ref-list-notebook");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("lab.md"),
        "---\ntype: \"[[notebook]]\"\n---\n# Lab\n",
    );

    let output = submit(
        &temp,
        &vault,
        "https://example.com/1 @lab\nhttps://example.com/2 @sase",
        true,
    );
    assert_success(&output);
    let json = parse_json(&output);
    let captures = json["captures"].as_array().expect("captures");
    assert_eq!(captures.len(), 2);
    assert_eq!(captures[0]["kind"], "notebook_note", "{json}");
    assert_eq!(captures[0]["relative_target"], "lab.md");
    assert_eq!(captures[0]["text"], "https://example.com/1");
    assert_eq!(captures[1]["kind"], "ref", "{json}");
    assert_eq!(captures[1]["ref"]["parent"]["route"], "sase");
}

#[test]
fn capture_mixed_list_and_draft_refuse_as_a_whole() {
    let temp = TempDir::new("bob-cli-capture-ref-mixed");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    // A list with an excluded host still refuses the queued link: the
    // whole batch refuses even though the first item stays a task.
    let mut command = capture(&temp, &vault, &["-d", "-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "https://github.com/org/repo\nhttps://example.com/1",
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["code"], "ref_parent_required", "{json}");
    assert_eq!(
        json["ref_parent_required"]["items"]
            .as_array()
            .expect("items")
            .len(),
        1,
        "{json}"
    );
    assert!(pending_files(&temp).is_empty(), "{json}");

    // A mixed task-and-URL draft refuses as a whole: nothing is written.
    let mut command = capture(&temp, &vault, &["-f", "json"]);
    let output =
        run_with_stdin(&mut command, "buy milk\n\nhttps://example.com/2");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["code"], "ref_parent_required", "{json}");
    assert!(pending_files(&temp).is_empty(), "{json}");
    assert!(
        !vault.join("mac_inbox.md").exists(),
        "mixed refusal writes nothing"
    );
}

#[test]
fn capture_library_hits_are_unchanged() {
    let temp = TempDir::new("bob-cli-capture-ref-library");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("ref/papers/captured.md"),
        "---\ntitle: Captured Post\nstatus: ready\nsource_url: https://example.com/captured\nsource_pdf: lib/papers/captured.pdf\n---\n\n- [ ] ^ref\n",
    );
    write_highlights_pdf(
        &vault.join("xlib/blogs/queued.pdf"),
        "- status: ready\n- parent: obsidian_ref\n- title: Queued Post\n- source_url: https://example.com/queued\n",
    );
    write_file(
        &vault.join("ref/blogs/legacy.md"),
        "---\ntitle: Legacy Post\nstatus: ready\nsource_url: https://example.com/legacy\n---\n\n- [ ] ^ref\n",
    );

    // Already in the library: success, no job, target names the note.
    let output = capture(
        &temp,
        &vault,
        &["-f", "json", "https://example.com/captured"],
    )
    .output()
    .expect("run in-library capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["placement"], "unchanged");
    assert_eq!(json["relative_target"], "ref/papers/captured.md");
    assert!(json["target"]
        .as_str()
        .unwrap_or_default()
        .ends_with("ref/papers/captured.md"));
    assert_eq!(json["ref"]["library"]["verdict"], "in_library");
    assert_eq!(json["ref"]["library"]["title"], "Captured Post");
    assert!(json["ref"].get("job").is_none(), "{json}");
    assert!(json["ref"].get("fallback").is_none(), "{json}");
    assert!(pending_files(&temp).is_empty());

    // A later listen request reports the explicit attach command; it never
    // upgrades this known capture or queues a second job implicitly.
    let output = capture(
        &temp,
        &vault,
        &["-f", "json", "https://example.com/captured %l"],
    )
    .output()
    .expect("run known percent-listen capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["placement"], "unchanged");
    assert_eq!(json["ref"]["listen"], true);
    assert!(
        json["ref"]["listen_hint"].as_str().is_some_and(|hint| {
            hint.contains("bob ref create https://example.com/captured -L")
                && !hint.contains("-P mac_inbox")
        }),
        "known listen request should show the explicit attach command: {json}"
    );
    assert!(pending_files(&temp).is_empty());

    // Already queued for scan: the intake PDF is the target.
    let output =
        capture(&temp, &vault, &["-f", "json", "https://example.com/queued"])
            .output()
            .expect("run in-intake capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["placement"], "unchanged");
    assert_eq!(json["ref"]["library"]["verdict"], "in_intake");
    assert_eq!(json["relative_target"], "xlib/blogs/queued.pdf");

    // Legacy-only with a default parent refuses like any queued verdict.
    // The routed form still queues a fresh copy.
    let output =
        capture(&temp, &vault, &["-f", "json", "https://example.com/legacy"])
            .output()
            .expect("run bare legacy capture");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["code"], "ref_parent_required", "{json}");
    assert_eq!(
        json["ref_parent_required"]["items"][0]["verdict"], "legacy",
        "{json}"
    );
    assert!(pending_files(&temp).is_empty(), "{json}");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output = capture(
        &temp,
        &vault,
        &["-f", "json", "https://example.com/legacy @sase"],
    )
    .output()
    .expect("run routed legacy capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["placement"], "queued");
    assert_eq!(json["ref"]["library"]["verdict"], "legacy");
    assert_eq!(json["ref"]["library"]["path"], "ref/blogs/legacy.md");
    assert_eq!(pending_files(&temp).len(), 1);
}

#[test]
fn capture_dry_run_routes_each_pdf_backed_list_source_to_library() {
    let temp = TempDir::new("bob-cli-capture-ref-list-source-url");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("ref/blogs/collection.md"),
        "---\ntitle: Collection\nsource_url:\n  - https://example.com/collection/one\n  - https://example.com/collection/two\nsource_pdf: lib/blogs/collection.pdf\n---\n\n- [ ] ^ref\n",
    );

    for url in [
        "https://example.com/collection/one",
        "https://example.com/collection/two",
    ] {
        let output = capture(&temp, &vault, &["-f", "json", "-d", url])
            .output()
            .expect("run dry-run capture for list URL");
        assert_success(&output);
        let json = parse_json(&output);
        assert_eq!(json["placement"], "unchanged", "{url}: {json}");
        assert_eq!(
            json["ref"]["library"]["verdict"], "in_library",
            "{url}: {json}"
        );
        assert_eq!(
            json["relative_target"], "ref/blogs/collection.md",
            "{url}: {json}"
        );
    }
    assert!(pending_files(&temp).is_empty(), "dry runs enqueue nothing");
}

#[test]
fn capture_spool_hit_is_clipping() {
    let temp = TempDir::new("bob-cli-capture-ref-clipping");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let pending = pending_dir(&temp);
    fs::create_dir_all(&pending).expect("create pending dir");
    fs::write(
        pending.join("seed.json"),
        format!(
            r#"{{"schema_version":1,"id":"seed","created_at":"2026-10-07T14:30:12-04:00","source":"capture","bob_dir":{},"url":"{}","cleaned_url":"{}","dedupe_key":"{}","display":"example.com/post","route_hint":"article","attempts":0,"fallback":{{"relative_target":"mac_inbox.md","task_line":{}}}}}"#,
            serde_json::json!(vault.to_string_lossy()),
            ARTICLE_URL,
            ARTICLE_URL,
            ARTICLE_URL,
            serde_json::json!(TASK_LINE),
        ),
    )
    .expect("seed pending job");

    let output = capture(&temp, &vault, &["-f", "json", ARTICLE_URL])
        .output()
        .expect("run clipping capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["placement"], "unchanged");
    assert_eq!(json["ref"]["library"]["verdict"], "clipping");
    assert!(!json["ref"]["listen"].as_bool().unwrap_or(false));
    assert_eq!(pending_files(&temp).len(), 1, "no duplicate job");
}

#[test]
fn capture_repeat_in_draft_is_duplicate() {
    let temp = TempDir::new("bob-cli-capture-ref-duplicate");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");

    // A bare repeat refuses on the first item; the duplicate never repairs it.
    let mut command = capture(&temp, &vault, &["-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "https://example.com/a\n\nhttps://example.com/a",
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["code"], "ref_parent_required", "{json}");
    let items = json["ref_parent_required"]["items"]
        .as_array()
        .expect("items");
    assert_eq!(items.len(), 1, "{json}");
    assert_eq!(items[0]["item"], 1, "{json}");
    assert!(pending_files(&temp).is_empty(), "{json}");

    // Bare-then-routed refuses (item 1 listed); routed-then-bare passes.
    let mut command = capture(&temp, &vault, &["-d", "-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "https://example.com/b\n\nhttps://example.com/b @sase",
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(parse_json(&output)["code"], "ref_parent_required");

    let mut command = capture(&temp, &vault, &["-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "https://example.com/c @sase\n\nhttps://example.com/c",
    );
    assert_success(&output);
    let json = parse_json(&output);
    let captures = json["captures"].as_array().expect("captures array");
    assert_eq!(captures.len(), 2, "{json}");
    assert_eq!(captures[0]["placement"], "queued", "{json}");
    assert_eq!(captures[0]["ref"]["parent"]["source"], "explicit", "{json}");
    assert_eq!(captures[1]["placement"], "unchanged", "{json}");
    assert_eq!(
        captures[1]["ref"]["library"]["verdict"], "duplicate",
        "{json}"
    );
    assert_eq!(
        captures[1]["ref"]["library"]["message"],
        "same link as item 1"
    );
    // One job for the routed pair.
    assert_eq!(pending_files(&temp).len(), 1);
}

#[test]
fn capture_human_wording_for_every_case() {
    let temp = TempDir::new("bob-cli-capture-ref-human");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("ref/papers/captured.md"),
        "---\ntitle: Captured Post\nstatus: ready\nsource_url: https://example.com/captured\nsource_pdf: lib/papers/captured.pdf\n---\n\n- [ ] ^ref\n",
    );
    write_highlights_pdf(
        &vault.join("xlib/blogs/queued.pdf"),
        "- status: ready\n- parent: obsidian_ref\n- title: Queued Post\n- source_url: https://example.com/queued\n",
    );
    write_file(
        &vault.join("ref/blogs/legacy.md"),
        "---\ntitle: Legacy Post\nstatus: ready\nsource_url: https://example.com/legacy\n---\n\n- [ ] ^ref\n",
    );
    let clipping_pending = state_dir(&temp).join("bob-cli/ref/jobs/pending");
    fs::create_dir_all(&clipping_pending).expect("create pending dir");
    fs::write(
        clipping_pending.join("seed.json"),
        format!(
            r#"{{"schema_version":1,"id":"seed","created_at":"2026-10-07T14:30:12-04:00","source":"capture","bob_dir":{},"url":"https://example.com/clipping","cleaned_url":"https://example.com/clipping","dedupe_key":"https://example.com/clipping","display":"example.com/clipping","route_hint":"article","attempts":0,"fallback":{{"relative_target":"mac_inbox.md","task_line":"- [ ] #task https://example.com/clipping [created::2026-10-07]"}}}}"#,
            serde_json::json!(vault.to_string_lossy()),
        ),
    )
    .expect("seed clipping job");

    let human_success = |args: &[&str]| -> String {
        let output = capture(&temp, &vault, args)
            .output()
            .expect("run human capture");
        assert_success(&output);
        stdout(&output)
    };
    let human_refusal = |args: &[&str]| -> String {
        let output = capture(&temp, &vault, args)
            .output()
            .expect("run human refusal");
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        stderr(&output)
    };

    assert!(
        human_refusal(&["-d", ARTICLE_URL]).contains(
            "example.com/post would become a reference, which needs a home"
        ),
        "bare dry-run refuses"
    );
    assert!(
        human_refusal(&[ARTICLE_URL]).contains(
            "example.com/post would become a reference, which needs a home"
        ),
        "bare real-run refuses"
    );
    assert_eq!(
        human_success(&["-d", "https://example.com/captured"]),
        "[dry-run] ok already in library  ref/papers/captured.md\n  Captured Post · queued\n"
    );
    assert_eq!(
        human_success(&["-d", "https://example.com/queued"]),
        "[dry-run] ok already queued  xlib/blogs/queued.pdf\n  waiting for bob ref scan\n"
    );
    assert!(
        human_refusal(&["-d", "https://example.com/legacy"]).contains(
            "example.com/legacy would become a reference, which needs a home"
        ),
        "bare legacy refuses"
    );
    assert_eq!(
        human_success(&["-d", "https://example.com/clipping"]),
        "[dry-run] ok already clipping  example.com/clipping\n  a pending ref job has this link · bob ref jobs\n"
    );
    assert_eq!(
        human_success(&["https://example.com/clipping"]),
        "✓ already clipping  example.com/clipping\n  a pending ref job has this link · bob ref jobs\n"
    );

    for dry in [true, false] {
        let mut args = vec!["-f", "human"];
        if dry {
            args.push("-d");
        }
        let mut command = capture(&temp, &vault, &args);
        let output = run_with_stdin(
            &mut command,
            "https://example.com/dup\n\nhttps://example.com/dup",
        );
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let report = stderr(&output);
        assert!(
            report.contains("example.com/dup would become a reference"),
            "bare duplicate pair refuses on item 1:\n{report}"
        );
    }
    let mut command = capture(&temp, &vault, &["-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "https://example.com/dup\n\nhttps://example.com/dup",
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(parse_json(&output)["code"], "ref_parent_required");
}

#[test]
fn capture_unknown_library_refuses_without_a_parent() {
    let temp = TempDir::new("bob-cli-capture-ref-unknown");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("ref")).expect("create ref dir");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            vault.join("ref"),
            fs::Permissions::from_mode(0o000),
        )
        .expect("make ref unreadable");
    }

    // A real run queues a pending job, which would read back as
    // `clipping` (not `unknown`) for the same URL — so every run uses a
    // distinct URL.
    let cases = [
        (true, "json", "https://example.com/post-dry-json"),
        (true, "human", "https://example.com/post-dry-human"),
        (false, "json", "https://example.com/post-real-json"),
        (false, "human", "https://example.com/post-real-human"),
    ];
    let mut outputs = Vec::new();
    for (dry, mode, url) in cases {
        if mode == "human" {
            let mut human_args = vec![];
            if dry {
                human_args.push("-d");
            }
            let human_out = capture(&temp, &vault, &human_args)
                .arg(url)
                .output()
                .expect("run unknown human capture");
            outputs.push((dry, mode, url, None, Some(human_out)));
        } else {
            let mut args = vec!["-f", "json"];
            if dry {
                args.push("-d");
            }
            let json_out = capture(&temp, &vault, &args)
                .arg(url)
                .output()
                .expect("run unknown capture");
            outputs.push((dry, mode, url, Some(json_out), None));
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            vault.join("ref"),
            fs::Permissions::from_mode(0o755),
        )
        .expect("restore ref");
    }

    for (dry, mode, url, json_out, human_out) in &outputs {
        if let Some(json_out) = json_out {
            assert_eq!(
                json_out.status.code(),
                Some(2),
                "{}",
                format_output(json_out)
            );
            let json = parse_json(json_out);
            assert_eq!(json["code"], "ref_parent_required", "{json}");
            assert_eq!(
                json["ref_parent_required"]["items"][0]["verdict"], "unknown",
                "{json}"
            );
        }
        if let Some(human_out) = human_out {
            assert_eq!(
                human_out.status.code(),
                Some(2),
                "{}",
                format_output(human_out)
            );
            let report = stderr(human_out);
            assert!(
                report.contains("would become a reference"),
                "bare unknown refuses (dry={dry}, mode={mode}, url={url}):\n{report}"
            );
        }
        let _ = (dry, mode, url);
    }
}

#[test]
fn capture_staged_write_failure_removes_jobs() {
    let temp = TempDir::new("bob-cli-capture-ref-rollback");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&vault, fs::Permissions::from_mode(0o555))
            .expect("make vault read-only");
    }

    let mut command = capture(&temp, &vault, &["-f", "json"]);
    let output = run_with_stdin(
        &mut command,
        "buy milk\n\nhttps://example.com/post @mac_inbox",
    );
    assert_eq!(output.status.code(), Some(1));
    let json = parse_json(&output);
    assert!(
        json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("removed ref jobs created by this capture"),
        "{json}"
    );
    assert!(pending_files(&temp).is_empty(), "job was rolled back");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&vault, fs::Permissions::from_mode(0o755))
            .expect("restore vault permissions");
    }
}

#[test]
fn capture_end_to_end_clips_through_the_worker() {
    let temp = TempDir::new("bob-cli-capture-ref-e2e");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path());

    let routed = format!("{ARTICLE_URL} @mac_inbox");
    let output = capture(&temp, &vault, &[routed.as_str()])
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .output()
        .expect("run real capture");
    assert_success(&output);
    assert_eq!(pending_files(&temp).len(), 1);

    // With the kick off, the worker drains the job on demand.
    let output = bob_command()
        .arg("ref")
        .arg("jobs")
        .arg("run")
        .env("XDG_STATE_HOME", state_dir(&temp))
        .env("BOB_DIR", &vault)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .output()
        .expect("run ref jobs");
    assert_success(&output);
    assert!(fake.called(), "the adapter must clip the article");
    assert!(
        vault.join("xlib/blogs/symphony_spec.pdf").is_file(),
        "intake PDF was clipped"
    );
    assert!(pending_files(&temp).is_empty());
    assert!(!vault.join("mac_inbox.md").exists(), "no fallback task");
}

#[test]
fn percent_listen_reference_runs_existing_worker_and_installs_audio() {
    let temp = TempDir::new("bob-cli-capture-ref-percent-listen-worker");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path());
    let (listen_log, listen_path) = setup_fake_listen_sase(&temp);
    let url = format!("{ARTICLE_URL} %l @mac_inbox");

    let output = capture(&temp, &vault, &["-f", "json", url.as_str()])
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_LISTEN_COMMAND", listen_command())
        .env("PATH", &listen_path)
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("BOB_REF_JOBS_KICK", "off")
        .output()
        .expect("queue percent-listen reference");
    assert_success(&output);
    let capture_json = parse_json(&output);
    assert_eq!(capture_json["kind"], "ref", "{capture_json}");
    assert_eq!(capture_json["ref"]["listen"], true, "{capture_json}");
    assert_eq!(pending_files(&temp).len(), 1);

    let output = bob_command()
        .arg("ref")
        .arg("jobs")
        .arg("run")
        .env("XDG_STATE_HOME", state_dir(&temp))
        .env("BOB_DIR", &vault)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_LISTEN_COMMAND", listen_command())
        .env("PATH", &listen_path)
        .env("FAKE_LISTEN_LOG", &listen_log)
        .output()
        .expect("drain listen reference job");
    assert_success(&output);
    let listen_args =
        fs::read_to_string(&listen_log).expect("read listen invocation");
    assert!(listen_args.contains(".pdf -o "), "{listen_args}");
    assert!(
        vault.join("xlib/blogs/symphony_spec.mp3").is_file(),
        "companion audio was installed"
    );
}

#[test]
fn failed_percent_listen_worker_keeps_listen_retry_guidance() {
    let temp = TempDir::new("bob-cli-capture-ref-percent-listen-failure");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_article_curl(temp.path());
    let (listen_log, listen_path) = setup_fake_listen_sase(&temp);

    let output = capture(
        &temp,
        &vault,
        &["-f", "json", "https://example.com/post %l @mac_inbox"],
    )
    .env("BOB_HIGHLIGHTS_CURL", &curl)
    .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
    .env("BOB_HIGHLIGHTS_LISTEN_COMMAND", listen_command())
    .env("PATH", &listen_path)
    .env("FAKE_LISTEN_LOG", &listen_log)
    .env("BOB_REF_JOBS_KICK", "off")
    .output()
    .expect("queue percent-listen reference");
    assert_success(&output);
    assert_eq!(parse_json(&output)["ref"]["listen"], true);

    let output = bob_command()
        .arg("ref")
        .arg("jobs")
        .arg("run")
        .env("XDG_STATE_HOME", state_dir(&temp))
        .env("BOB_DIR", &vault)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_LISTEN_COMMAND", listen_command())
        .env("PATH", &listen_path)
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("FAKE_LISTEN_EXIT", "4")
        .output()
        .expect("run failing listen job");
    assert_success(&output);
    assert!(listen_log.is_file(), "listen runner was invoked");
    let inbox = fs::read_to_string(vault.join("mac_inbox.md"))
        .expect("read failed-job fallback");
    assert!(
        inbox.contains(
            "retry: bob ref create https://example.com/post -P mac_inbox -L"
        ),
        "listen retry guidance must retain -L:\n{inbox}"
    );
}

#[test]
fn capture_end_to_end_falls_back_on_blocked() {
    let temp = TempDir::new("bob-cli-capture-ref-fallback");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let fake = FakeClip::new(&temp, "fake");
    fake.respond(&failure_response("blocked", "Bot wall", "try later"));
    let curl = write_article_curl(temp.path());

    let routed = format!("{ARTICLE_URL} @mac_inbox");
    let output = capture(&temp, &vault, &[routed.as_str()])
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .output()
        .expect("run real capture");
    assert_success(&output);

    let output = bob_command()
        .arg("ref")
        .arg("jobs")
        .arg("run")
        .env("XDG_STATE_HOME", state_dir(&temp))
        .env("BOB_DIR", &vault)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .output()
        .expect("run ref jobs");
    assert_success(&output);
    // The fallback is exactly the routing-off task line plus the ⚠️ child.
    assert_eq!(
        fs::read_to_string(vault.join("mac_inbox.md")).expect("read inbox"),
        format!("{TASK_LINE}\n\t- ⚠️ Clip failed (blocked): blocked: Bot wall · retry: bob ref create {ARTICLE_URL} -P mac_inbox\n")
    );
}

#[test]
fn queued_job_ids_deduplicate_a_claim_overlap_and_keep_extra_jobs() {
    let temp = TempDir::new("bob-cli-capture-ref-claim-overlap");
    let pending = pending_dir(&temp);
    let running = state_dir(&temp).join("bob-cli/ref/jobs/running");
    fs::create_dir_all(&pending).expect("create pending directory");
    fs::create_dir_all(&running).expect("create running directory");

    let claimed_id = "claimed-job";
    fs::write(pending.join(format!("{claimed_id}.json")), "{}")
        .expect("write pending copy");
    fs::write(running.join(format!("{claimed_id}.json")), "{}")
        .expect("write running copy");

    // This is the valid overlap during move_job's install-before-remove
    // transition. The old physical-path count reports two for one job.
    assert_eq!(queued_files(&temp).len(), 2);
    assert_eq!(
        queued_job_ids(&temp),
        BTreeSet::from([claimed_id.to_string()])
    );

    let extra_id = "unexpected-job";
    fs::write(running.join(format!("{extra_id}.json")), "{}")
        .expect("write distinct running job");
    assert_eq!(
        queued_job_ids(&temp),
        BTreeSet::from([claimed_id.to_string(), extra_id.to_string()]),
        "deduplicating a claim overlap must preserve distinct jobs"
    );
}

#[test]
fn capture_with_kick_returns_before_the_clip_finishes() {
    let temp = TempDir::new("bob-cli-capture-ref-kick");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    // A slow adapter: if the kick held the call's pipes open, this
    // capture would take the whole wait to return. The test ends the wait
    // early once it has seen the capture return.
    let slow = temp.path().join("slow-clip.sh");
    let release = temp.path().join("release-clip");
    write_executable(
        &slow,
        &format!(
            "#!/bin/sh\ntries=0\nwhile [ ! -e {} ] && [ $tries -lt 200 ]; do\n  sleep 0.1\n  tries=$((tries + 1))\ndone\n",
            shell_single_quote(path_str(&release))
        ),
    );
    let curl = write_article_curl(temp.path());

    let started = Instant::now();
    let routed = format!("{ARTICLE_URL} @mac_inbox");
    let output = capture(&temp, &vault, &["-f", "json", routed.as_str()])
        .env_remove("BOB_REF_JOBS_KICK")
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("BOB_WEB_CLIP_ADAPTER", &slow)
        .output()
        .expect("run kicking capture");
    let elapsed = started.elapsed();
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["placement"], "queued", "{json}");
    let job_id = json["ref"]["job"]["id"]
        .as_str()
        .expect("capture reports queued job id");
    assert!(
        elapsed.as_secs() < 10,
        "capture must return before the 20s clip finishes (took {elapsed:?})"
    );
    assert_eq!(
        queued_job_ids(&temp),
        BTreeSet::from([job_id.to_string()]),
        "pending/running jobs must contain exactly the capture's queued id; {json}"
    );

    fs::write(&release, "").expect("release the slow adapter");
    wait_for_worker(&temp);
}

#[test]
fn capture_parse_reports_ref_mode_and_span() {
    let temp = TempDir::new("bob-cli-capture-ref-parse");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");

    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(ARTICLE_URL)
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
    assert_eq!(json["mode"], "ref");
    assert_eq!(
        json["spans"],
        serde_json::json!([{"start": 0, "end": 24, "kind": "ref_url"}])
    );

    // `-R` keeps parse and capture in agreement: the URL stays a task.
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("-R")
        .arg("--")
        .arg(ARTICLE_URL)
        .output()
        .expect("run capture-parse with -R");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
    assert_eq!(json["mode"], "task");

    // A URL-list block reports one item per line with exact ranges.
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg("https://example.com/1\nhttps://example.com/2")
        .output()
        .expect("run capture-parse list");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
    let items = json["items"].as_array().expect("items array");
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|item| item["mode"] == "ref"));
}

#[test]
fn percent_listen_reference_never_reads_clipboard_and_queues_listen_job() {
    let temp = TempDir::new("bob-cli-capture-ref-percent-listen");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let marker = temp.path().join("clipboard-called");
    let clipboard = temp.path().join("failing-clipboard.sh");
    write_executable(
        &clipboard,
        &format!(
            "#!/bin/sh\necho called >> {}\nexit 1\n",
            shell_single_quote(path_str(&marker))
        ),
    );
    // A bare `%l` reference refuses; the typed hatch queues with listen.
    let bare = format!("{ARXIV_PDF_URL} %l");
    let bare_out = capture(&temp, &vault, &["-d", "-f", "json", bare.as_str()])
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env("BOB_REF_JOBS_KICK", "off")
        .output()
        .expect("bare percent-listen refuses");
    assert_eq!(
        bare_out.status.code(),
        Some(2),
        "{}",
        format_output(&bare_out)
    );
    assert_eq!(parse_json(&bare_out)["code"], "ref_parent_required");
    assert!(!marker.exists(), "refusal must not read clipboard");
    let draft = format!("{ARXIV_PDF_URL} %l @mac_inbox");

    let parsed = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(&draft)
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .output()
        .expect("parse percent-listen reference");
    assert_success(&parsed);
    let parsed_json: serde_json::Value =
        serde_json::from_slice(&parsed.stdout).expect("capture-parse JSON");
    assert_eq!(parsed_json["mode"], "ref", "{parsed_json}");
    assert_eq!(parsed_json["ref_listen"], true, "{parsed_json}");
    assert!(parsed_json["spans"].as_array().unwrap().iter().any(|span| {
        span["kind"] == "directive"
            && span["start"] == ARXIV_PDF_URL.len() + 1
            && span["end"] == ARXIV_PDF_URL.len() + 3
    }));
    assert!(!marker.exists(), "parse must not read clipboard");

    let mixed = format!("{draft}\n\n{ARTICLE_URL} @mac_inbox");
    let parsed = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(&mixed)
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .output()
        .expect("parse mixed percent-listen references");
    assert_success(&parsed);
    let mixed_json: serde_json::Value = serde_json::from_slice(&parsed.stdout)
        .expect("mixed capture-parse JSON");
    assert_eq!(mixed_json["items"][0]["ref_listen"], true, "{mixed_json}");
    assert!(
        !mixed_json["items"][1]["ref_listen"]
            .as_bool()
            .unwrap_or(false),
        "{mixed_json}"
    );
    assert_eq!(mixed_json["items"][0]["mode"], "ref", "{mixed_json}");
    assert_eq!(mixed_json["items"][1]["mode"], "ref", "{mixed_json}");
    assert!(!marker.exists(), "mixed parse must not read clipboard");

    // The live-preview form deliberately sets --no-clip. The explicit
    // preview also leaves clip expansion enabled; both parse the same ref.
    for args in [
        vec!["-d", "-n", "-f", "json", draft.as_str()],
        vec!["-d", "-f", "json", draft.as_str()],
    ] {
        let output = capture(&temp, &vault, &args)
            .env("BOB_CLIPBOARD_CMD", &clipboard)
            .env("BOB_REF_JOBS_KICK", "off")
            .output()
            .expect("preview percent-listen reference");
        assert_success(&output);
        let json = parse_json(&output);
        assert_eq!(json["kind"], "ref", "{json}");
        assert_eq!(json["ref"]["listen"], true, "{json}");
        assert_eq!(json["text"], ARXIV_PDF_URL, "{json}");
        assert!(!marker.exists(), "preview must not read clipboard");
    }
    assert!(pending_files(&temp).is_empty(), "previews enqueue nothing");
    assert!(
        !vault.join("mac_inbox.md").exists(),
        "previews write no task"
    );

    let output = capture(&temp, &vault, &["-f", "json", draft.as_str()])
        .env("BOB_CLIPBOARD_CMD", &clipboard)
        .env("BOB_REF_JOBS_KICK", "off")
        .output()
        .expect("submit percent-listen reference");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref", "{json}");
    assert_eq!(json["ref"]["listen"], true, "{json}");
    assert_eq!(json["ref"]["url"], ARXIV_PDF_URL, "{json}");
    assert_eq!(
        json["ref"]["dedupe_key"], "https://arxiv.org/abs/2609.12039",
        "{json}"
    );
    assert_eq!(json["ref"]["job"]["state"], "pending", "{json}");
    let jobs = pending_files(&temp);
    assert_eq!(jobs.len(), 1, "{json}");
    let job: serde_json::Value =
        serde_json::from_slice(&fs::read(&jobs[0]).expect("read queued job"))
            .expect("job JSON");
    assert_eq!(job["listen"], true, "{job}");
    assert_eq!(job["url"], ARXIV_PDF_URL, "{job}");
    assert_eq!(
        job["dedupe_key"], "https://arxiv.org/abs/2609.12039",
        "{job}"
    );
    assert_eq!(job["parent"], "mac_inbox", "{job}");
    assert!(!marker.exists(), "capture must not read clipboard");
    assert!(
        !vault.join("mac_inbox.md").exists(),
        "no duplicate inbox task"
    );
}

#[test]
fn explicit_url_clip_forms_keep_the_clipboard_path() {
    let temp = TempDir::new("bob-cli-capture-ref-percent-clip-optout");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let marker = temp.path().join("clipboard-called");
    let clipboard = temp.path().join("clipboard.sh");
    write_executable(
        &clipboard,
        &format!(
            "#!/bin/sh\necho called >> {}\nprintf 'copied value\\n'\n",
            shell_single_quote(path_str(&marker))
        ),
    );
    let marked_url = format!("{ARTICLE_URL} %c");
    let listen_url = format!("{ARTICLE_URL} %c");

    for args in [
        vec!["-d", "-f", "json", marked_url.as_str()],
        vec!["-d", "-f", "json", "-R", listen_url.as_str()],
    ] {
        let output = capture(&temp, &vault, &args)
            .env("BOB_CLIPBOARD_CMD", &clipboard)
            .output()
            .expect("run explicit clipboard capture");
        assert_success(&output);
        assert_eq!(parse_json(&output)["kind"], "task");
        assert!(marker.exists(), "explicit clipboard request must read it");
        fs::remove_file(&marker).expect("reset clipboard marker");
    }

    let forced =
        capture(&temp, &vault, &["-d", "-f", "json", "-c", ARTICLE_URL])
            .env("BOB_CLIPBOARD_CMD", &clipboard)
            .output()
            .expect("run forced clipboard capture");
    assert_success(&forced);
    assert_eq!(parse_json(&forced)["kind"], "task");
    assert!(marker.exists(), "--clip must read the clipboard");
}

#[test]
fn capture_ref_parent_selection_reports_canonical_routes_and_hints() {
    let temp = TempDir::new("bob-cli-capture-ref-parent");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("bob.md"),
        "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"bob-cli\"]\n---\n",
    );

    // Explicit trailing route resolves canonically with its source.
    let output =
        capture(&temp, &vault, &["-d", "-f", "json", ARTICLE_URL, "@sase"])
            .output()
            .expect("run explicit capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "ref");
    assert_eq!(json["ref"]["parent"]["route"], "sase");
    assert_eq!(json["ref"]["parent"]["source"], "explicit");
    assert_eq!(json["ref"]["parent"]["alias"], serde_json::Value::Null);

    // Leading route and alias canonicalization.
    let output = capture(
        &temp,
        &vault,
        &["-d", "-f", "json", "@bob-cli", ARTICLE_URL],
    )
    .output()
    .expect("run alias capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ref"]["parent"]["route"], "bob");
    assert_eq!(json["ref"]["parent"]["source"], "explicit");
    assert_eq!(json["ref"]["parent"]["alias"], "bob-cli");

    // Forced `-r` is an explicit parent.
    let output = capture(
        &temp,
        &vault,
        &["-d", "-f", "json", "-r", "sase", ARTICLE_URL],
    )
    .output()
    .expect("run forced capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ref"]["parent"]["route"], "sase");
    assert_eq!(json["ref"]["parent"]["source"], "explicit");

    // A bare URL refuses instead of defaulting to the inbox.
    let output = capture(&temp, &vault, &["-d", "-f", "json", ARTICLE_URL])
        .output()
        .expect("run default capture");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["code"], "ref_parent_required", "{json}");
    assert_eq!(json["ref_parent_required"]["items"][0]["url"], ARTICLE_URL);
    // The typed inbox hatch still queues explicitly.
    let output = capture(
        &temp,
        &vault,
        &["-d", "-f", "json", ARTICLE_URL, "@mac_inbox"],
    )
    .output()
    .expect("run typed inbox capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ref"]["parent"]["route"], "mac_inbox");
    assert_eq!(json["ref"]["parent"]["source"], "explicit");

    // Unknown routes fail with hints and queue nothing.
    let output =
        capture(&temp, &vault, &["-d", "-f", "json", ARTICLE_URL, "@nope"])
            .output()
            .expect("run unknown capture");
    assert!(!output.status.success());
    let body = format_output(&output);
    assert!(body.contains("no area or project named 'nope'"), "{body}");
    assert!(pending_files(&temp).is_empty(), "no job on error");

    // `capture-parse` reports the lexical parent outside `needs`.
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(format!("{ARTICLE_URL} @sase"))
        .output()
        .expect("run explicit parse");
    assert_success(&output);
    let json: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("parse JSON");
    assert_eq!(json["mode"], "ref");
    assert_eq!(json["ref_parent"]["token"], "sase");
    assert_eq!(json["ref_parent"]["source"], "explicit");

    // Staged jobs and fallbacks carry the resolved parent.
    let output = capture(&temp, &vault, &["-f", "json", ARTICLE_URL, "@sase"])
        .output()
        .expect("run staged capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["ref"]["parent"]["route"], "sase");
    assert_eq!(json["ref"]["fallback"]["relative_target"], "sase.md");
    assert!(json["ref"]["fallback"]["task_line"]
        .as_str()
        .unwrap_or_default()
        .contains(ARTICLE_URL));
}

#[test]
fn capture_ref_parent_required_covers_edges() {
    let temp = TempDir::new("bob-cli-capture-ref-edges");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/papers/known.md"),
        "---\ntitle: Known Post\nstatus: ready\nsource_url: https://example.com/known\nsource_pdf: lib/papers/known.pdf\n---\n\n- [ ] ^ref\n",
    );

    // `-R` keeps a bare URL an inbox task, never a refusal.
    let output =
        capture(&temp, &vault, &["-d", "-f", "json", "-R", ARTICLE_URL])
            .output()
            .expect("run no-ref capture");
    assert_success(&output);
    let json = parse_json(&output);
    assert_eq!(json["kind"], "task", "{json}");
    assert!(json.get("ref").is_none(), "{json}");

    // An explicit-route typo on an unchanged item still errors with the
    // resolver hint, not the refusal.
    let output = capture(
        &temp,
        &vault,
        &["-d", "-f", "json", "https://example.com/known @nope"],
    )
    .output()
    .expect("run typo capture");
    assert!(!output.status.success());
    let body = format_output(&output);
    assert!(body.contains("no area or project named 'nope'"), "{body}");
    assert!(pending_files(&temp).is_empty(), "no job on resolver error");

    // Template-row URLs refuse with `insert_at: null`.
    let draft = "https://example.com/{0} %t\n\nfoo\nbar\n";
    let output = capture(&temp, &vault, &["-d", "-f", "json", draft])
        .output()
        .expect("run template refusal");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let json = parse_json(&output);
    assert_eq!(json["code"], "ref_parent_required", "{json}");
    let items = json["ref_parent_required"]["items"]
        .as_array()
        .expect("items");
    assert_eq!(items.len(), 2, "{json}");
    assert!(
        items.iter().all(|item| item["insert_at"].is_null()),
        "{json}"
    );

    // `%l` on a bare URL follows the same rule, routed or refused together.
    let output = capture(
        &temp,
        &vault,
        &["-d", "-f", "json", "https://example.com/x %l"],
    )
    .output()
    .expect("run bare listen refusal");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(parse_json(&output)["code"], "ref_parent_required");
}
