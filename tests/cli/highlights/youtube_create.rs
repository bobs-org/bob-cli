//! The YouTube video route in `bob ref create`: single-video URLs
//! become `videos` references printed as Short Posters or Long-Form
//! Video Dossiers, with full `find`, `rename`, `reread`, `overwrite`,
//! and `doctor` support.

use super::fake_clip::FakeClip;
use super::ingest::seed_synced_vault;
use super::youtube_fake::{
    FakeYoutube, LONG_CANONICAL, LONG_ID, LONG_STEM, SHORT_CANONICAL,
    SHORT_CLEAN_TITLE, SHORT_ID, SHORT_RAW_TITLE, SHORT_STEM,
};
use crate::support::*;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct VideoRun {
    temp: TempDir,
    vault: PathBuf,
    youtube: FakeYoutube,
    adapter: FakeClip,
}

fn fixture(prefix: &str, synced: bool) -> VideoRun {
    let temp = TempDir::new(prefix);
    let vault = if synced {
        seed_synced_vault(&temp).0
    } else {
        let vault = temp.path().join("vault");
        write_area_note(&vault.join("sase.md"), "SASE");
        vault
    };
    VideoRun {
        youtube: FakeYoutube::new(&temp),
        adapter: FakeClip::new(&temp, "adapter"),
        temp,
        vault,
    }
}

impl VideoRun {
    fn ref_command(&self, subcommand: &[&str]) -> Command {
        let mut command = bob_command();
        command
            .arg("ref")
            .args(subcommand)
            .env("BOB_DIR", &self.vault)
            .env("NO_COLOR", "1")
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
            .env("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0")
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                self.temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                self.temp.path().join("vault-sync.json"),
            )
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env("XDG_CONFIG_HOME", self.temp.path().join("config"))
            .env("HOME", self.temp.path().join("home"))
            .env("BOB_HIGHLIGHTS_CURL", &self.youtube.curl)
            .env("FAKE_CURL_ROOT", &self.youtube.root)
            .env("BOB_WEB_CLIP_ADAPTER", &self.adapter.path)
            .env(
                "BOB_TEST_FIXTURE_PDF",
                self.adapter.root.join("fixture.pdf"),
            )
            .env("BOB_NOW", "2026-12-19 10:00:00");
        command
    }

    fn create(&self, args: &[&str]) -> Output {
        let mut cmd = self.ref_command(&["create"]);
        cmd.args(args).arg("-b").arg(&self.vault);
        cmd.output().expect("run bob ref create")
    }

    fn note(&self, route: &str) -> String {
        fs::read_to_string(self.vault.join(route))
            .unwrap_or_else(|error| panic!("read {route}: {error}"))
    }

    fn stage_source_view(&self, html: &str) {
        let render = self.temp.path().join("render");
        fs::create_dir_all(&render).expect("create render dir");
        let source = render.join("source.html");
        fs::write(&source, html).expect("write source view");
        let response = serde_json::json!({
            "protocol": 1,
            "ok": true,
            "op": "render",
            "pdf_bytes": 2400,
            "source_html": source.to_string_lossy(),
            "images": {"total": 1, "kept": 1, "skipped_small": 0, "failed": 0},
            "warnings": [],
        });
        self.adapter
            .respond_render(&serde_json::to_string(&response).expect("JSON"));
    }
}

fn pandoc_available() -> bool {
    Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn dry_run_previews_short_and_longform_without_rendering_or_writing() {
    let run = fixture("bob-cli-youtube-dry-run", false);
    let output = run.create(&[
        &format!("https://youtube.com/shorts/{SHORT_ID}"),
        "-P",
        "sase",
        "-d",
    ]);
    assert_success(&output);
    let report = stdout(&output);
    for expected in [
        "[dry-run] ok would create Highlights-ready video PDF",
        &format!("source: {SHORT_CANONICAL} (YouTube video)"),
        &format!("xlib/videos/{SHORT_STEM}.pdf"),
        &format!("title: {SHORT_CLEAN_TITLE}"),
        "author: Gasisa AI · published: 2026-12-17",
        "duration: 45 sec · format: short · chapters: 0 · cover: yes",
        &format!("- source_url: {SHORT_CANONICAL}"),
        "- duration_seconds: 45",
        "- video_format: short",
        "writes: none",
    ] {
        assert!(
            report.contains(expected),
            "missing `{expected}` in:\n{report}"
        );
    }
    assert!(!run.adapter.render_called(), "dry run never renders");
    assert!(!run.vault.join("xlib").exists());

    // Long-form with `?t=83` shows chapter count and copyable moment link.
    let long_out = run.create(&[
        &format!("https://youtu.be/{LONG_ID}?si=share&t=83"),
        "-P",
        "sase",
        "-d",
    ]);
    assert_success(&long_out);
    let long_report = stdout(&long_out);
    for expected in [
        &format!("source: {LONG_CANONICAL} (YouTube video)"),
        "format: standard · chapters: 3 · cover: yes",
        &format!("moment: [1:23]({LONG_CANONICAL}&t=83s)"),
        "- video_format: standard",
        "- shared_at_seconds: 83",
    ] {
        assert!(
            long_report.contains(expected),
            "missing `{expected}` in:\n{long_report}"
        );
    }
}

#[test]
fn create_find_rename_and_doctor_roundtrip_on_short_and_longform() {
    let run = fixture("bob-cli-youtube-roundtrip", true);
    run.stage_source_view(
        "<!doctype html><html><body><article><h1>Credits to Gasisa AI</h1>\
         <p><a href=\"https://www.youtube.com/watch?v=CikQoscoTsQ\">Watch</a></p>\
         </article></body></html>",
    );
    let short_out = run.create(&[
        &format!("https://youtube.com/shorts/{SHORT_ID}"),
        "-P",
        "sase",
    ]);
    assert_success(&short_out);
    let short_note = run.note(&format!("ref/videos/{SHORT_STEM}.md"));
    assert!(
        short_note.contains("ref_type: videos")
            && short_note.contains(&format!("title: \"{SHORT_CLEAN_TITLE}\""))
            && short_note
                .contains(&format!("source_url: \"{SHORT_CANONICAL}\""))
            && short_note.contains("duration_seconds: 45")
            && short_note.contains("video_format: short")
            && !short_note.contains("#shorts")
            && !short_note.contains("[!chapters]")
            && !short_note.contains("<iframe"),
        "{short_note}"
    );
    assert!(run
        .vault
        .join(format!("lib/videos/{SHORT_STEM}.pdf"))
        .is_file());
    let short_payload = run.adapter.rendered_article();
    assert_eq!(short_payload["kind"], "youtube_video", "{short_payload}");
    assert_eq!(
        short_payload["youtube_video"]["video_format"], "short",
        "{short_payload}"
    );

    if pandoc_available() {
        let store_ptr = short_note
            .lines()
            .find_map(|line| line.strip_prefix("source_markdown: "))
            .expect("source_markdown pointer")
            .trim();
        let store_dir =
            run.vault.join(store_ptr).parent().unwrap().to_path_buf();
        let video_json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(store_dir.join("video.json"))
                .expect("video.json"),
        )
        .expect("parse video.json");
        assert_eq!(video_json["video_id"], SHORT_ID);
        assert_eq!(video_json["original_title"], SHORT_RAW_TITLE);
        assert_eq!(video_json["video_format"], "short");
        assert_eq!(video_json["duration_seconds"], 45);
    }

    // Long-form with chapters and `?t=83`.
    run.stage_source_view(
        "<!doctype html><html><body><article><h1>Rust Async Deep Dive</h1>\
         <ul><li><a href=\"https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=83s\">1:23 Executors</a></li></ul>\
         </article></body></html>",
    );
    let long_out = run.create(&[
        &format!("https://youtu.be/{LONG_ID}?t=83"),
        "-P",
        "sase",
    ]);
    assert_success(&long_out);
    let long_note = run.note(&format!("ref/videos/{LONG_STEM}.md"));
    assert!(
        long_note.contains("video_format: standard")
            && long_note.contains("shared_at_seconds: 83")
            && !long_note.contains("[!chapters]"),
        "{long_note}"
    );
    let long_payload = run.adapter.rendered_article();
    assert_eq!(
        long_payload["youtube_video"]["chapters"]
            .as_array()
            .expect("chapters")
            .len(),
        3,
        "{long_payload}"
    );

    // `bob ref find youtube:<ID>` resolves both.
    let find_short = run
        .ref_command(&["find", &format!("youtube:{SHORT_ID}"), "-f", "json"])
        .output()
        .expect("find short");
    assert_success(&find_short);
    let find_json: serde_json::Value =
        serde_json::from_str(&stdout(&find_short)).expect("find json");
    assert_eq!(find_json["results"][0]["query_kind"], "youtube");
    assert_eq!(
        find_json["results"][0]["matches"][0]["ref"]["path"],
        format!("ref/videos/{SHORT_STEM}.md")
    );

    // `bob ref rename` renames files cleanly and keeps `youtube:<ID>` lookup.
    let rename_out = run
        .ref_command(&["rename", SHORT_STEM, "renamed_short"])
        .output()
        .expect("rename video");
    assert_success(&rename_out);
    assert!(run.vault.join("ref/videos/renamed_short.md").is_file());
    assert!(run.vault.join("lib/videos/renamed_short.pdf").is_file());
    let find_renamed = run
        .ref_command(&["find", &format!("youtube:{SHORT_ID}"), "-f", "json"])
        .output()
        .expect("find renamed short");
    assert_success(&find_renamed);
    let find_renamed_json: serde_json::Value =
        serde_json::from_str(&stdout(&find_renamed)).expect("find json");
    assert_eq!(
        find_renamed_json["results"][0]["matches"][0]["ref"]["path"],
        "ref/videos/renamed_short.md"
    );

    // `bob ref doctor` passes cleanly with zero video.json or source_markdown issues.
    let doctor_out = run
        .ref_command(&["doctor", "--no-hooks"])
        .output()
        .expect("doctor");
    assert_success(&doctor_out);
    let doctor_report = stdout(&doctor_out);
    assert!(
        doctor_report.contains("result: ok"),
        "doctor should pass cleanly:\n{doctor_report}"
    );
}

#[test]
fn duplicate_with_timestamp_prints_moment_link_and_refuses_before_fetch() {
    let run = fixture("bob-cli-youtube-duplicate-moment", true);
    let first = run.create(&[SHORT_CANONICAL, "-P", "sase"]);
    assert_success(&first);

    run.youtube.clear_requests();
    let dup = run.create(&[&format!("https://youtu.be/{SHORT_ID}?t=83")]);
    assert_eq!(dup.status.code(), Some(1), "{}", format_output(&dup));
    let err = stderr(&dup);
    assert!(
        err.contains("already captured:")
            && err.contains(&format!(
                "hint: moment: [1:23]({SHORT_CANONICAL}&t=83s)"
            )),
        "{err}"
    );
    assert!(
        run.youtube.requests().is_empty(),
        "no fetch on duplicate refusal"
    );
}

#[test]
fn overrides_enrich_off_and_api_key_work() {
    let run = fixture("bob-cli-youtube-overrides", false);
    let out = run.create(&[
        SHORT_CANONICAL,
        "-P",
        "sase",
        "-d",
        "-T",
        "Custom Title",
        "-A",
        "Custom Channel",
        "-p",
        "2026-01-02",
        "-N",
        "custom_video_stem",
    ]);
    assert_success(&out);
    let report = stdout(&out);
    assert!(
        report.contains("title: Custom Title")
            && report
                .contains("author: Custom Channel · published: 2026-01-02")
            && report.contains("xlib/videos/custom_video_stem.pdf"),
        "{report}"
    );

    // `highlights.youtube.enrich: off` skips /shorts and /watch fetches.
    let cfg_dir = run.temp.path().join("config/bob");
    fs::create_dir_all(&cfg_dir).expect("create config dir");
    let cfg_file = cfg_dir.join("config.yml");
    fs::write(&cfg_file, "highlights:\n  youtube:\n    enrich: off\n")
        .expect("write config");
    run.youtube.clear_requests();
    let mut off_cmd = run.ref_command(&["create"]);
    off_cmd
        .args([LONG_CANONICAL, "-P", "sase", "-d"])
        .arg("-b")
        .arg(&run.vault)
        .env("BOB_CONFIG_FILE", &cfg_file);
    let off_out = off_cmd.output().expect("run with enrich off");
    assert_success(&off_out);
    let requests = run.youtube.requests();
    assert!(
        requests.iter().all(|url| !url.contains("/shorts/")
            && !url.starts_with("https://www.youtube.com/watch")),
        "enrich: off should only fetch oEmbed + poster: {requests:?}"
    );

    // Reset config to auto and verify optional `BOB_YOUTUBE_API_KEY` upgrades duration.
    fs::remove_file(cfg_dir.join("config.yml")).expect("remove config");
    let api_id = "ApiTestId11";
    run.youtube.serve_oembed(
        api_id,
        200,
        r#"{"title":"API Video","author_name":"Chan"}"#,
    );
    run.youtube.serve_shorts(api_id, 303, "");
    run.youtube.serve_watch(api_id, 404, "");
    run.youtube.serve_api(
        api_id,
        "secret-key",
        200,
        r#"{"items":[{"snippet":{"publishedAt":"2026-11-10T00:00:00Z","channelTitle":"Chan","description":"API desc"},"contentDetails":{"duration":"PT15M"}}]}"#,
    );
    let mut cmd = run.ref_command(&["create"]);
    cmd.args([
        &format!("https://www.youtube.com/watch?v={api_id}"),
        "-P",
        "sase",
        "-d",
    ])
    .arg("-b")
    .arg(&run.vault)
    .env("BOB_YOUTUBE_API_KEY", "secret-key");
    let api_out = cmd.output().expect("run with API key");
    assert_success(&api_out);
    let api_report = stdout(&api_out);
    assert!(
        api_report.contains("duration: 15 min")
            && api_report.contains("published: 2026-11-10")
            && api_report.contains("- duration_seconds: 900"),
        "{api_report}"
    );
}

#[test]
fn unsupported_urls_listen_collections_and_book_flags_refuse_early() {
    let run = fixture("bob-cli-youtube-refusals", false);
    let music_url = format!("https://music.youtube.com/watch?v={SHORT_ID}");
    for (url, snippet) in [
        (
            music_url.as_str(),
            "YouTube Music links are not video references",
        ),
        (
            "https://youtube.com/clip/xyz",
            "copy the video link, not the clip",
        ),
        (
            "https://youtube.com/playlist?list=PL123",
            "YouTube playlists are not single-video references",
        ),
        (
            "https://youtube.com/@creator",
            "YouTube channel pages are not video references",
        ),
    ] {
        let out = run.create(&[url, "-P", "sase"]);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{url}: {}",
            format_output(&out)
        );
        assert!(stderr(&out).contains(snippet), "{url}: {}", stderr(&out));
    }

    let listen_out = run.create(&[SHORT_CANONICAL, "-P", "sase", "-L"]);
    assert_eq!(listen_out.status.code(), Some(2));
    assert!(stderr(&listen_out)
        .contains("--listen does not apply to YouTube videos"));

    let coll_out = run.create(&[
        SHORT_CANONICAL,
        "https://example.com/article",
        "-P",
        "sase",
    ]);
    assert_eq!(coll_out.status.code(), Some(2));
    assert!(
        stderr(&coll_out).contains("YouTube videos are captured one at a time")
    );

    let book_out = run.create(&[SHORT_CANONICAL, "-P", "sase", "-W"]);
    assert_eq!(book_out.status.code(), Some(2));
    assert!(stderr(&book_out).contains("do not apply to the video route"));

    assert!(
        run.youtube.requests().is_empty(),
        "refusals must perform zero network work"
    );
}

#[test]
fn reread_and_overwrite_keep_identity_and_stage_video_json() {
    let run = fixture("bob-cli-youtube-recapture", true);
    run.stage_source_view(
        "<!doctype html><html><body><article><h1>Credits to Gasisa AI</h1></article></body></html>",
    );
    assert_success(&run.create(&[SHORT_CANONICAL, "-P", "sase"]));

    let reread = run.create(&[SHORT_CANONICAL, "-f"]);
    assert_success(&reread);
    assert!(stdout(&reread).contains("reread:"));
    assert!(run
        .vault
        .join(format!("ref/videos/{SHORT_STEM}__v2.md"))
        .is_file());

    let overwrite = run.create(&[
        SHORT_CANONICAL,
        "-f",
        "overwrite",
        "-N",
        SHORT_STEM,
        "-T",
        "Replaced Video Title",
    ]);
    assert_success(&overwrite);
    assert!(
        stdout(&overwrite).contains(&format!("overwrite: videos/{SHORT_STEM}"))
    );
    let note = run.note(&format!("ref/videos/{SHORT_STEM}.md"));
    assert!(
        note.contains("Replaced Video Title")
            && note.contains(&format!("id: {SHORT_STEM}\n")),
        "{note}"
    );
}

#[test]
fn dry_run_previews_the_link_to_the_task_that_asked() {
    let run = fixture("bob-cli-youtube-relate-to", false);
    write_file(
        &run.vault.join("sase_bob.md"),
        "# SASE Bob\n\n- [ ] #task Ask ^ask\n",
    );
    let args = [SHORT_CANONICAL, "-P", "sase", "-d", "-R", "sase_bob:ask"];
    let output = run.create(&args);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("\nrelate_to: [[sase_bob#^ask]]\n"),
        "{report}"
    );
    let output = run.create(&[&args[..], &["-j"]].concat());
    assert_success(&output);
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("JSON dry run");
    assert_eq!(report["relate_to"]["link"], "[[sase_bob#^ask]]");
}
