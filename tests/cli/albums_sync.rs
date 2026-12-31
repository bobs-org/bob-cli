//! Album records-index maintenance, guarded writes, and nightly integration.

use crate::support::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant},
};

const ALBUM: &str = "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places.\ntracks: false\nrecord:\n  noun: restaurant\n  fields:\n    status:\n      values: {to_try: To try, liked: Liked}\n---\n\n# Restaurants\n";
const RECORD: &str = "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: One\nstatus: to_try\n---\n";
const BROKEN_ALBUM: &str = "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Broken.\nrecord:\n  fields: {}\n---\n\n# Broken\n\n## Keep this text\n";

fn write(vault: &Path, path: &str, contents: &str) {
    write_file(&vault.join(path), contents);
}

fn fixture(temp: &TempDir, with_broken: bool) -> PathBuf {
    let (vault, _remote, _peer) = init_vault_sync_pair(temp);
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(&vault, "eat.md", ALBUM);
    write(&vault, "eat/one.md", RECORD);
    if with_broken {
        fs::create_dir_all(vault.join("broken")).expect("broken folder");
        write(&vault, "broken.md", BROKEN_ALBUM);
        write(
            &vault,
            "broken/record.md",
            &RECORD.replace("[[eat]]", "[[broken]]"),
        );
    }
    commit_all(&vault, "album fixture");
    vault
}

fn tracks_fixture(temp: &TempDir) -> PathBuf {
    let vault = fixture(temp, false);
    let album = fs::read_to_string(vault.join("eat.md")).expect("album");
    write(
        &vault,
        "eat.md",
        &album.replace("tracks: false", "tracks: true"),
    );
    commit_all(&vault, "enable album tracks");
    vault
}

fn link_blind_track_digest(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut cursor = 0;
    while cursor < text.len() {
        let remaining = &text[cursor..];
        let embed = remaining.starts_with("![[");
        let link = remaining.starts_with("[[");
        if embed || link {
            let inner_start = cursor + if embed { 3 } else { 2 };
            if let Some(relative_end) = text[inner_start..].find("]]") {
                let end = inner_start + relative_end + 2;
                collapsed.push_str("[[]]");
                cursor = end;
                continue;
            }
        }
        let next = remaining.chars().next().expect("valid string cursor");
        collapsed.push(next);
        cursor += next.len_utf8();
    }
    Sha256::digest(collapsed.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn walk_fixture(temp: &TempDir, records: &[(&str, &str)]) -> PathBuf {
    let (vault, _remote, _peer) = init_vault_sync_pair(temp);
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(&vault, "eat.md", ALBUM);
    for (stem, title) in records {
        let record = RECORD.replace("title: One", &format!("title: {title}"));
        write(&vault, &format!("eat/{stem}.md"), &record);
    }
    commit_all(&vault, "walk fixture");
    vault
}

fn walk_line(vault: &Path, relative: &str) -> String {
    fs::read_to_string(vault.join(relative))
        .expect("record")
        .lines()
        .find(|line| line.contains("|↑ "))
        .unwrap_or_else(|| panic!("missing walk line in {relative}"))
        .to_owned()
}

fn commit_all(vault: &Path, message: &str) {
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", message]);
    git_in(vault, ["push", "-q"]);
}

fn albums_command(vault: &Path, temp: &TempDir, args: &[&str]) -> Command {
    let home = temp.path().join("home-dir");
    fs::create_dir_all(&home).expect("home");
    let mut command = bob_command();
    command
        .arg("albums")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", "2026-11-09 09:14:00")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(temp))
        .env("HOME", home)
        .env("HOSTNAME", "Athena Test")
        .env("XDG_CACHE_HOME", temp.path().join("cache"));
    command
}

fn run(vault: &Path, temp: &TempDir, args: &[&str]) -> Output {
    albums_command(vault, temp, args)
        .output()
        .expect("run bob albums")
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!("expected JSON ({error}):\n{}", format_output(output))
    })
}

fn head(vault: &Path) -> String {
    stdout(&git_in(vault, ["rev-parse", "HEAD"]))
        .trim()
        .to_owned()
}

fn subject(vault: &Path) -> String {
    stdout(&git_in(vault, ["log", "-1", "--format=%s"]))
        .trim()
        .to_owned()
}

fn changed_paths(payload: &Value) -> Vec<String> {
    payload["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_owned())
        .collect()
}

fn diff_for<'a>(payload: &'a Value, path: &str) -> &'a str {
    payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["path"] == path)
        .and_then(|change| change["diff"].as_str())
        .unwrap_or_else(|| panic!("missing diff for {path}: {payload}"))
}

#[test]
fn dry_run_shows_index_and_catalog_diffs_without_writing() {
    let temp = TempDir::new("album-sync-dry");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(&vault, "eat.md", ALBUM);
    write(&vault, "eat/one.md", RECORD);
    let before_album = fs::read(vault.join("eat.md")).unwrap();
    let before_body = fs::read(vault.join("body.md")).unwrap();
    let output = run(&vault, &temp, &["sync", "-d", "-f", "json"]);

    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["dry_run"], true);
    assert_eq!(changed_paths(&payload), ["body.md", "eat.md", "eat/one.md"]);
    assert!(diff_for(&payload, "eat.md").contains("> [!records] 1 restaurant"));
    assert!(diff_for(&payload, "body.md").contains("> [!albums]"));
    assert!(diff_for(&payload, "eat/one.md").contains("[[eat|↑"));
    let kinds: Vec<(&str, &str)> = payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            (
                change["path"].as_str().unwrap(),
                change["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(kinds.contains(&("eat.md", "index")));
    assert!(kinds.contains(&("body.md", "catalog")));
    assert!(kinds.contains(&("eat/one.md", "walk")));
    assert_eq!(payload["counts"]["walk_lines"], 1);
    assert_eq!(payload["catalogs"][0]["path"], "body.md");
    assert_eq!(payload["catalogs"][0]["state"], "missing");
    assert_eq!(fs::read(vault.join("eat.md")).unwrap(), before_album);
    assert_eq!(fs::read(vault.join("body.md")).unwrap(), before_body);
    assert!(!vault.join(".git").exists());
}

#[test]
fn track_sync_creates_all_choices_once_and_reports_json() {
    let temp = TempDir::new("album-track-sync-create");
    let vault = tracks_fixture(&temp);
    let listed = run(&vault, &temp, &["list", "-f", "json"]);
    assert_eq!(listed.status.code(), Some(0), "{}", format_output(&listed));
    let listed_json = json(&listed);
    let listed_tracks = &listed_json["albums"][0]["tracks"];
    assert_eq!(listed_tracks["state"], "stale");
    assert_eq!(listed_tracks["selection"], "default");
    assert_eq!(listed_tracks["total"], 2);
    assert_eq!(listed_tracks["counts"]["missing"], 2);
    assert_eq!(
        listed_tracks["items"][0]["path"],
        "eat/tracks/status/to_try.md"
    );
    assert_eq!(
        listed_tracks["items"][1]["path"],
        "eat/tracks/status/liked.md"
    );
    assert!(listed_tracks["items"][0]["latest"].is_null());
    assert!(listed_tracks["items"][0]["breakdown"].is_null());
    assert_eq!(listed_tracks["items"][1]["count"], 0);
    assert!(listed_tracks["items"][1]["latest"].is_null());
    assert!(listed_tracks["items"][1]["breakdown"].is_null());
    assert!(listed_json["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|capability| capability == "album_tracks_v1"));
    assert!(listed_json["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|capability| capability == "album_choice_descriptions_v1"));

    let dry = run(&vault, &temp, &["sync", "-d", "-f", "json"]);
    assert_eq!(dry.status.code(), Some(0), "{}", format_output(&dry));
    let dry_json = json(&dry);
    let dry_tracks = dry_json["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "track")
        .collect::<Vec<_>>();
    assert_eq!(dry_tracks.len(), 2);
    assert!(dry_tracks.iter().all(|change| change["action"] == "create"));
    assert!(dry_tracks
        .iter()
        .all(|change| { change["diff"].as_str().unwrap().contains("+---") }));
    assert!(!vault.join("eat/tracks").exists());

    let first = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(first.status.code(), Some(0), "{}", format_output(&first));
    let payload = json(&first);
    assert_eq!(payload["counts"]["tracks"], 2);
    assert!(payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "track")
        .all(|change| change["action"] == "create"));
    assert_eq!(payload["commit"]["subject"], "albums: sync (5 notes)");
    for choice in ["to_try", "liked"] {
        let track = fs::read_to_string(
            vault.join(format!("eat/tracks/status/{choice}.md")),
        )
        .expect("track file");
        assert!(
            track
                .starts_with("---\nparent: \"[[eat]]\"\ntype: \"[[track]]\"\n"),
            "{track}"
        );
        assert!(track.contains("[!track]"), "{track}");
        if choice == "to_try" {
            assert!(track.contains("## One"), "{track}");
        }
    }
    assert_eq!(payload["albums"][0]["tracks"]["state"], "current");
    assert_eq!(payload["albums"][0]["tracks"]["counts"]["current"], 2);
    assert_eq!(payload["albums"][0]["records"], 1);
    assert_eq!(payload["counts"]["records"], 1);
    assert!(
        !payload["albums"][0]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["code"] == "album_child_reparent"),
        "{payload:?}"
    );
    assert!(
        !payload["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["code"] == "album_child_reparent"),
        "{payload:?}"
    );

    let second = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(second.status.code(), Some(0), "{}", format_output(&second));
    assert_eq!(json(&second)["changed"], serde_json::json!([]));
    assert_eq!(json(&second)["counts"]["tracks"], 0);
}

#[test]
fn track_report_includes_latest_status_breakdown_and_empty_track() {
    let temp = TempDir::new("album-track-report-breakdown");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(
        &vault,
        "eat.md",
        "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Notes.\ntracks: [section]\nrecord:\n  noun: zettel\n  fields:\n    status:\n      values: {seed: Seed, ready: Ready}\n    section:\n      values: {focus: Focus, backlog: Backlog}\n---\n\n# Notes\n",
    );
    write(
        &vault,
        "eat/first.md",
        "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: First\ncreated: 2026-12-01\nstatus: ready\nsection: focus\n---\n",
    );
    write(
        &vault,
        "eat/second.md",
        "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: Second\ncreated: 2026-12-03\nstatus: seed\nsection: focus\n---\n",
    );
    write(
        &vault,
        "eat/third.md",
        "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: Third\ncreated: 2026-12-02\nsection: focus\n---\n",
    );
    commit_all(&vault, "track report fixture");

    let listed = run(&vault, &temp, &["list", "-f", "json"]);
    assert_eq!(listed.status.code(), Some(0), "{}", format_output(&listed));
    let listed_json = json(&listed);
    let items = listed_json["albums"][0]["tracks"]["items"]
        .as_array()
        .expect("track items");
    let focus = items
        .iter()
        .find(|item| item["value"] == "focus")
        .expect("focus item");
    assert_eq!(focus["latest"], "2026-12-03");
    assert_eq!(focus["breakdown"]["field"], "status");
    assert_eq!(focus["breakdown"]["needs_status"], 1);
    assert_eq!(focus["breakdown"]["groups"].as_array().unwrap().len(), 2);
    assert!(focus["breakdown"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .any(|group| group["value"] == "ready" && group["count"] == 1));
    assert!(focus["breakdown"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .any(|group| group["value"] == "seed" && group["count"] == 1));

    let backlog = items
        .iter()
        .find(|item| item["value"] == "backlog")
        .expect("empty backlog item");
    assert_eq!(backlog["count"], 0);
    assert!(backlog["latest"].is_null());
    assert_eq!(backlog["breakdown"]["field"], "status");
    assert_eq!(backlog["breakdown"]["groups"], serde_json::json!([]));
    assert_eq!(backlog["breakdown"]["needs_status"], 0);
}

#[test]
fn track_report_breakdown_is_null_without_status_grouping() {
    let temp = TempDir::new("album-track-report-no-status");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(
        &vault,
        "eat.md",
        "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Notes.\ntracks: [section]\nrecord:\n  noun: zettel\n  fields:\n    category:\n      values: {essay: Essay, note: Note}\n    section:\n      values: {focus: Focus}\n---\n\n# Notes\n",
    );
    write(
        &vault,
        "eat/first.md",
        "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: First\ncategory: essay\nsection: focus\n---\n",
    );
    commit_all(&vault, "track report without status fixture");

    let listed = run(&vault, &temp, &["list", "-f", "json"]);
    assert_eq!(listed.status.code(), Some(0), "{}", format_output(&listed));
    let item = &json(&listed)["albums"][0]["tracks"]["items"][0];
    assert_eq!(item["value"], "focus");
    assert!(item["breakdown"].is_null());
}

#[test]
fn valid_legacy_track_is_stale_and_sync_rewrites_its_header() {
    let temp = TempDir::new("album-track-legacy-header");
    let vault = tracks_fixture(&temp);
    let initial = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        initial.status.code(),
        Some(0),
        "{}",
        format_output(&initial)
    );

    let path = vault.join("eat/tracks/status/to_try.md");
    let current = fs::read_to_string(&path).expect("generated track");
    let (content, _) = current
        .split_once("<!-- bob:track v1 sha256:")
        .expect("track trailer");
    let legacy_content = content.replace(
        "> [!track] 1 restaurant\n> Every restaurant in [[eat|Restaurants]] whose Status is To try.\n",
        "> [!track] 1 restaurant Every restaurant in [[eat|Restaurants]]\n> whose Status is To try.\n",
    );
    assert_ne!(legacy_content, content);
    let legacy = format!(
        "{legacy_content}<!-- bob:track v1 sha256:{} -->\n",
        link_blind_track_digest(&legacy_content)
    );
    assert!(legacy.contains(
        "> [!track] 1 restaurant Every restaurant in [[eat|Restaurants]]\n> whose Status is To try."
    ));
    write(&vault, "eat/tracks/status/to_try.md", &legacy);
    commit_all(&vault, "restore legacy track header shape");

    let listed = run(&vault, &temp, &["list", "-f", "json"]);
    assert_eq!(listed.status.code(), Some(0), "{}", format_output(&listed));
    assert_eq!(
        json(&listed)["albums"][0]["tracks"]["items"][0]["state"],
        "stale"
    );

    let refreshed = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        refreshed.status.code(),
        Some(0),
        "{}",
        format_output(&refreshed)
    );
    assert_eq!(json(&refreshed)["counts"]["tracks"], 1);
    let rewritten = fs::read_to_string(path).expect("rewritten track");
    assert!(rewritten.contains(
        "> [!track] 1 restaurant\n> Every restaurant in [[eat|Restaurants]] whose Status is To try."
    ));
    assert!(!rewritten.contains(
        "> [!track] 1 restaurant Every restaurant in [[eat|Restaurants]]"
    ));
}

#[test]
fn valid_parentless_track_is_stale_and_sync_adds_its_parent() {
    let temp = TempDir::new("album-track-parentless");
    let vault = tracks_fixture(&temp);
    let initial = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        initial.status.code(),
        Some(0),
        "{}",
        format_output(&initial)
    );

    let path = vault.join("eat/tracks/status/to_try.md");
    let current = fs::read_to_string(&path).expect("generated track");
    let (content, _) = current
        .split_once("<!-- bob:track v1 sha256:")
        .expect("track trailer");
    let parentless_content = content.replace("parent: \"[[eat]]\"\n", "");
    assert_ne!(parentless_content, content);
    assert!(!parentless_content.contains("parent:"));
    let parentless = format!(
        "{parentless_content}<!-- bob:track v1 sha256:{} -->\n",
        link_blind_track_digest(&parentless_content)
    );
    write(&vault, "eat/tracks/status/to_try.md", &parentless);
    commit_all(&vault, "restore parentless track");

    let listed = run(&vault, &temp, &["list", "-f", "json"]);
    assert_eq!(listed.status.code(), Some(0), "{}", format_output(&listed));
    assert_eq!(
        json(&listed)["albums"][0]["tracks"]["items"][0]["state"],
        "stale"
    );

    let refreshed = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        refreshed.status.code(),
        Some(0),
        "{}",
        format_output(&refreshed)
    );
    assert_eq!(json(&refreshed)["counts"]["tracks"], 1);
    let rewritten = fs::read_to_string(path).expect("rewritten track");
    assert!(rewritten.contains("parent: \"[[eat]]\""), "{rewritten}");
}

#[test]
fn track_sync_honors_false_and_prunes_empty_track_directories() {
    let temp = TempDir::new("album-track-sync-off");
    let vault = tracks_fixture(&temp);
    let first = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(first.status.code(), Some(0), "{}", format_output(&first));

    let album = fs::read_to_string(vault.join("eat.md")).expect("album");
    write(
        &vault,
        "eat.md",
        &album.replace("tracks: true", "tracks: false"),
    );
    commit_all(&vault, "disable album tracks");
    let off = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(off.status.code(), Some(0), "{}", format_output(&off));
    let payload = json(&off);
    assert_eq!(payload["counts"]["tracks"], 2);
    let track_changes = payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "track")
        .collect::<Vec<_>>();
    assert_eq!(track_changes.len(), 2);
    assert!(track_changes
        .iter()
        .all(|change| change["action"] == "delete"));
    assert!(!vault.join("eat/tracks").exists());
    assert_eq!(payload["albums"][0]["tracks"]["state"], "off");
}

#[test]
fn removed_choice_deletes_its_track_and_updates_the_ring() {
    let temp = TempDir::new("album-track-remove-choice");
    let vault = tracks_fixture(&temp);
    let initial = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        initial.status.code(),
        Some(0),
        "{}",
        format_output(&initial)
    );

    let album = fs::read_to_string(vault.join("eat.md")).expect("album");
    write(&vault, "eat.md", &album.replace(", liked: Liked", ""));
    commit_all(&vault, "remove one choice");
    let changed = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        changed.status.code(),
        Some(0),
        "{}",
        format_output(&changed)
    );
    let payload = json(&changed);
    assert_eq!(payload["counts"]["tracks"], 2);
    let actions = payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "track")
        .map(|change| {
            (
                change["path"].as_str().unwrap(),
                change["action"].as_str().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        actions,
        [
            ("eat/tracks/status/liked.md", "delete"),
            ("eat/tracks/status/to_try.md", "update"),
        ]
    );
    assert!(!vault.join("eat/tracks/status/liked.md").exists());
    let remaining =
        fs::read_to_string(vault.join("eat/tracks/status/to_try.md"))
            .expect("remaining choice track");
    assert!(!remaining.contains("/liked|"), "{remaining}");
    assert_eq!(payload["albums"][0]["tracks"]["total"], 1);
    assert_eq!(payload["albums"][0]["tracks"]["state"], "current");
}

#[test]
fn invalid_track_selection_holds_existing_pages() {
    let temp = TempDir::new("album-track-invalid-selection");
    let vault = tracks_fixture(&temp);
    let initial = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        initial.status.code(),
        Some(0),
        "{}",
        format_output(&initial)
    );
    let before = fs::read(vault.join("eat/tracks/status/to_try.md")).unwrap();

    let album = fs::read_to_string(vault.join("eat.md")).expect("album");
    write(
        &vault,
        "eat.md",
        &album.replace("tracks: true", "tracks: 42"),
    );
    commit_all(&vault, "author invalid tracks selector");
    let held = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(held.status.code(), Some(0), "{}", format_output(&held));
    let payload = json(&held);
    assert_eq!(payload["counts"]["tracks"], 0);
    assert_eq!(payload["albums"][0]["tracks"]["state"], "held");
    assert_eq!(payload["albums"][0]["tracks"]["selection"], "invalid");
    assert_eq!(
        fs::read(vault.join("eat/tracks/status/to_try.md")).unwrap(),
        before
    );
    assert!(payload["albums"][0]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|issue| issue["code"] == "album_tracks_invalid"));
}

#[test]
fn track_planning_scales_to_a_hundred_records() {
    let temp = TempDir::new("album-track-plan-100");
    let vault = tracks_fixture(&temp);
    for index in 2..=100 {
        let stem = format!("record_{index:03}");
        let record =
            RECORD.replace("title: One", &format!("title: Record {index:03}"));
        write(&vault, &format!("eat/{stem}.md"), &record);
    }
    commit_all(&vault, "add one hundred track records");

    let started = Instant::now();
    let output = run(&vault, &temp, &["sync", "-d", "-f", "json"]);
    let elapsed = started.elapsed();
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let payload = json(&output);
    let tracks = &payload["albums"][0]["tracks"];
    assert_eq!(tracks["items"][0]["count"], 100);
    assert_eq!(tracks["items"][1]["count"], 0);
    assert_eq!(payload["counts"]["tracks"], 2);
    assert!(
        elapsed < Duration::from_secs(15),
        "100-record dry plan took {elapsed:?}"
    );
}

#[test]
fn nightly_writes_tracks_and_records_tidy_keeps_them_current() {
    let temp = TempDir::new("album-nightly-tracks");
    let vault = tracks_fixture(&temp);
    let home = temp.path().join("home-dir");
    fs::create_dir_all(&home).expect("home");
    let mut nightly = bob_command();
    nightly
        .arg("nightly")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-11-09 09:14:00")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(&temp))
        .env("HOME", &home)
        .env("HOSTNAME", "Athena Test")
        .env("XDG_CACHE_HOME", temp.path().join("cache"));
    let nightly_output = nightly.output().expect("run nightly");
    assert_eq!(
        nightly_output.status.code(),
        Some(0),
        "{}",
        format_output(&nightly_output)
    );
    let track_path = vault.join("eat/tracks/status/to_try.md");
    let before_tidy = fs::read(&track_path).expect("nightly track");

    let mut tidy = bob_command();
    tidy.args(["records", "tidy", "-f", "json"])
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-11-09 09:14:00")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(&temp))
        .env("HOME", home)
        .env("HOSTNAME", "Athena Test")
        .env("XDG_CACHE_HOME", temp.path().join("cache"));
    let tidy_output = tidy.output().expect("run records tidy");
    assert_eq!(
        tidy_output.status.code(),
        Some(0),
        "{}",
        format_output(&tidy_output)
    );
    assert_eq!(
        fs::read(&track_path).expect("track after tidy"),
        before_tidy
    );
    let check = run(&vault, &temp, &["check", "-f", "json"]);
    assert_eq!(check.status.code(), Some(0), "{}", format_output(&check));
    assert_eq!(json(&check)["albums"][0]["tracks"]["state"], "current");
}

#[test]
fn edited_track_is_preserved_and_deleting_it_allows_regeneration() {
    let temp = TempDir::new("album-track-edited");
    let vault = tracks_fixture(&temp);
    let initial = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        initial.status.code(),
        Some(0),
        "{}",
        format_output(&initial)
    );

    let path = vault.join("eat/tracks/status/to_try.md");
    let before = fs::read_to_string(&path).expect("track");
    write(
        &vault,
        "eat/tracks/status/to_try.md",
        &format!("{before}\nHand edit.\n"),
    );
    commit_all(&vault, "edit generated track");
    let held = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(held.status.code(), Some(0), "{}", format_output(&held));
    let held_json = json(&held);
    assert_eq!(held_json["counts"]["tracks"], 0);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!("{before}\nHand edit.\n")
    );
    assert!(held_json["albums"][0]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|issue| issue["code"] == "album_track_edited"));
    assert_eq!(held_json["albums"][0]["tracks"]["counts"]["edited"], 1);

    fs::remove_file(&path).expect("delete edited track");
    commit_all(&vault, "delete edited track");
    let regenerated = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        regenerated.status.code(),
        Some(0),
        "{}",
        format_output(&regenerated)
    );
    assert!(fs::read_to_string(&path)
        .unwrap()
        .contains("<!-- bob:track v1 sha256:"));
    assert_eq!(json(&regenerated)["counts"]["tracks"], 1);
}

#[test]
fn handmade_orphan_is_reported_and_kept() {
    let temp = TempDir::new("album-track-orphan");
    let vault = tracks_fixture(&temp);
    let initial = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        initial.status.code(),
        Some(0),
        "{}",
        format_output(&initial)
    );
    let orphan = "eat/tracks/status/old.md";
    write(&vault, orphan, "# My own page\n");
    commit_all(&vault, "add unowned track orphan");

    let output = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(payload["counts"]["tracks"], 0);
    assert_eq!(
        fs::read_to_string(vault.join(orphan)).unwrap(),
        "# My own page\n"
    );
    assert_eq!(payload["albums"][0]["tracks"]["orphans"][0]["path"], orphan);
    assert_eq!(
        payload["albums"][0]["tracks"]["orphans"][0]["bob_written"],
        false
    );
    assert!(payload["albums"][0]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|issue| issue["code"] == "album_track_orphan"));
}

#[test]
fn real_sync_commits_indexes_and_catalogs_then_becomes_a_noop() {
    let temp = TempDir::new("album-sync-real");
    let vault = fixture(&temp, false);
    let before = head(&vault);

    let first = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(first.status.code(), Some(0), "{}", format_output(&first));
    let payload = json(&first);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["command"], "sync");
    assert_eq!(payload["commit"]["subject"], "albums: sync (3 notes)");
    assert_eq!(changed_paths(&payload), ["body.md", "eat.md", "eat/one.md"]);
    assert_eq!(payload["counts"]["walk_lines"], 1);
    assert_eq!(payload["albums"][0]["index"]["state"], "current");
    assert_eq!(payload["albums"][0]["walk"]["state"], "current");
    assert_eq!(payload["catalogs"][0]["state"], "current");
    assert_ne!(head(&vault), before);
    assert_eq!(subject(&vault), "albums: sync (3 notes)");
    let body = fs::read_to_string(vault.join("body.md")).unwrap();
    assert!(body.contains("> [!albums]"), "{body}");
    assert!(body.contains("[[eat|Restaurants]]"), "{body}");
    let one = fs::read_to_string(vault.join("eat/one.md")).unwrap();
    assert!(one.contains("[[eat|↑"), "{one}");
    assert_eq!(
        stdout(&git_in(
            &vault,
            ["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"],
        ))
        .trim(),
        "body.md\neat.md\neat/one.md"
    );

    let after_first = head(&vault);
    let second = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(second.status.code(), Some(0), "{}", format_output(&second));
    let payload = json(&second);
    assert_eq!(payload["changed"], serde_json::json!([]));
    assert_eq!(payload["commit"], Value::Null);
    assert_eq!(payload["sync"]["post"], "skipped");
    assert_eq!(head(&vault), after_first);
}

#[test]
fn walk_sync_writes_two_and_three_member_rings() {
    let temp = TempDir::new("album-sync-walk-rings");
    let vault = walk_fixture(&temp, &[("apple", "Apple"), ("mango", "Mango")]);

    let first = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(first.status.code(), Some(0), "{}", format_output(&first));
    let payload = json(&first);
    assert_eq!(payload["counts"]["walk_lines"], 2);
    assert_eq!(
        walk_line(&vault, "eat/apple.md"),
        "[[eat/mango|‹ Mango]] · [[eat|↑ Restaurants]] · [[eat/mango|Mango ›]]"
    );
    assert_eq!(
        walk_line(&vault, "eat/mango.md"),
        "[[eat/apple|‹ Apple]] · [[eat|↑ Restaurants]] · [[eat/apple|Apple ›]]"
    );
    let lime = RECORD.replace("title: One", "title: Lime");
    write(&vault, "eat/lime.md", &lime);
    commit_all(&vault, "add third record");
    let second = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(second.status.code(), Some(0), "{}", format_output(&second));
    let payload = json(&second);
    assert_eq!(payload["counts"]["walk_lines"], 3);
    let changed_walk_lines = payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "walk")
        .count();
    assert_eq!(payload["counts"]["walk_lines"], changed_walk_lines);
    assert_eq!(
        walk_line(&vault, "eat/apple.md"),
        "[[eat/mango|‹ Mango]] · [[eat|↑ Restaurants]] · [[eat/lime|Lime ›]]"
    );
    assert_eq!(
        walk_line(&vault, "eat/lime.md"),
        "[[eat/apple|‹ Apple]] · [[eat|↑ Restaurants]] · [[eat/mango|Mango ›]]"
    );
    assert_eq!(
        walk_line(&vault, "eat/mango.md"),
        "[[eat/lime|‹ Lime]] · [[eat|↑ Restaurants]] · [[eat/apple|Apple ›]]"
    );

    let third = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(third.status.code(), Some(0), "{}", format_output(&third));
    let payload = json(&third);
    assert_eq!(changed_paths(&payload), Vec::<String>::new());
    assert_eq!(payload["commit"], Value::Null);
    assert_eq!(payload["sync"]["post"], "skipped");
}

#[test]
fn walk_sync_repairs_only_the_retitle_and_delete_radius() {
    let temp = TempDir::new("album-sync-walk-radius");
    let vault = walk_fixture(
        &temp,
        &[
            ("alpha", "Alpha"),
            ("bravo", "Bravo"),
            ("charlie", "Charlie"),
            ("delta", "Delta"),
            ("echo", "Echo"),
        ],
    );
    let initial = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        initial.status.code(),
        Some(0),
        "{}",
        format_output(&initial)
    );
    let charlie_before = fs::read(vault.join("eat/charlie.md")).unwrap();
    let echo_path = vault.join("eat/echo.md");
    let echo = fs::read_to_string(&echo_path).unwrap();
    write(
        &vault,
        "eat/echo.md",
        &echo.replace("title: Echo", "title: Between"),
    );
    commit_all(&vault, "retitle echo between alpha and bravo");
    let retitle = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        retitle.status.code(),
        Some(0),
        "{}",
        format_output(&retitle)
    );
    let payload = json(&retitle);
    assert!(payload["counts"]["walk_lines"].as_u64().unwrap() <= 5);
    assert_eq!(
        fs::read(vault.join("eat/charlie.md")).unwrap(),
        charlie_before,
        "Charlie is outside the old and new neighbourhoods"
    );

    fs::remove_file(&echo_path).expect("delete retitled record");
    commit_all(&vault, "delete between record");
    let delete = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(delete.status.code(), Some(0), "{}", format_output(&delete));
    let payload = json(&delete);
    assert_eq!(payload["counts"]["walk_lines"], 2);
    let walk_paths = payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "walk")
        .map(|change| change["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(walk_paths, ["eat/alpha.md", "eat/bravo.md"]);
}

#[test]
fn walk_sync_heals_an_obsidian_rename_rewrite() {
    let temp = TempDir::new("album-sync-walk-obsidian-rename");
    let vault = walk_fixture(
        &temp,
        &[("apple", "Apple"), ("lime", "Lime"), ("mango", "Mango")],
    );
    let initial = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        initial.status.code(),
        Some(0),
        "{}",
        format_output(&initial)
    );

    fs::rename(vault.join("eat/lime.md"), vault.join("eat/lemon.md"))
        .expect("rename record as Obsidian does");
    let renamed = fs::read_to_string(vault.join("eat/lemon.md")).unwrap();
    write(
        &vault,
        "eat/lemon.md",
        &renamed.replace("title: Lime", "title: Lemon"),
    );
    let mut neighbors = Vec::new();
    for path in ["eat/apple.md", "eat/mango.md"] {
        let before = fs::read_to_string(vault.join(path)).unwrap();
        let rewritten = before.replace("[[eat/lime|", "[[lemon|");
        assert_ne!(before, rewritten);
        write(&vault, path, &rewritten);
        neighbors.push((path, before));
    }
    commit_all(&vault, "Obsidian rename with shortest-path walk arms");
    let lemon_before = fs::read(vault.join("eat/lemon.md")).unwrap();

    let check = run(&vault, &temp, &["check", "-f", "json"]);
    assert_eq!(check.status.code(), Some(0), "{}", format_output(&check));
    let payload = json(&check);
    let album = payload["albums"]
        .as_array()
        .unwrap()
        .iter()
        .find(|album| album["stem"] == "eat")
        .unwrap();
    assert_eq!(album["walk"]["state"], "stale");
    assert_eq!(album["walk"]["counts"]["stale"], 2);
    assert_eq!(album["walk"]["counts"]["damaged"], 0);
    assert!(!album["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|issue| issue["code"] == "album_walk_damaged"));

    let sync = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(sync.status.code(), Some(0), "{}", format_output(&sync));
    let payload = json(&sync);
    assert_eq!(payload["counts"]["walk_lines"], 2);
    let walk_paths = payload["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "walk")
        .map(|change| change["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(walk_paths, ["eat/apple.md", "eat/mango.md"]);
    for (path, before) in neighbors {
        assert_eq!(
            fs::read_to_string(vault.join(path)).unwrap(),
            before
                .replace("eat/lime", "eat/lemon")
                .replace("Lime", "Lemon"),
            "only the renamed neighbor's path and label change in {path}"
        );
    }
    assert_eq!(fs::read(vault.join("eat/lemon.md")).unwrap(), lemon_before);

    let again = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(again.status.code(), Some(0), "{}", format_output(&again));
    let payload = json(&again);
    assert_eq!(changed_paths(&payload), Vec::<String>::new());
    assert_eq!(payload["commit"], Value::Null);
    assert_eq!(payload["counts"]["walk_lines"], 0);
}

#[test]
fn walk_sync_leaves_a_damaged_line_and_warns() {
    let temp = TempDir::new("album-sync-walk-damaged");
    let vault = walk_fixture(&temp, &[("apple", "Apple"), ("mango", "Mango")]);
    let damaged_line =
        "[[eat/mango|‹ Mango]] · [[eat|↑ Restaurants]] · [[eat/mango|Mango ›]] extra";
    let apple = format!(
        "{}\n{damaged_line}\n",
        RECORD.replace("title: One", "title: Apple")
    );
    write(&vault, "eat/apple.md", &apple);
    commit_all(&vault, "add damaged walk line");
    let apple_before = fs::read(vault.join("eat/apple.md")).unwrap();

    let check = run(&vault, &temp, &["check", "-f", "json"]);
    assert_eq!(check.status.code(), Some(0), "{}", format_output(&check));
    let payload = json(&check);
    let album = payload["albums"]
        .as_array()
        .unwrap()
        .iter()
        .find(|album| album["stem"] == "eat")
        .unwrap();
    assert_eq!(album["walk"]["state"], "damaged");
    assert_eq!(album["walk"]["counts"]["damaged"], 1);
    let warning = album["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["code"] == "album_walk_damaged")
        .expect("damaged walk warning");
    assert!(warning["message"].as_str().unwrap().contains("1 records"));
    assert!(warning["message"]
        .as_str()
        .unwrap()
        .contains("eat/apple.md"));

    let sync = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(sync.status.code(), Some(0), "{}", format_output(&sync));
    let payload = json(&sync);
    assert_eq!(payload["counts"]["walk_lines"], 1);
    assert_eq!(fs::read(vault.join("eat/apple.md")).unwrap(), apple_before);
    assert_eq!(
        walk_line(&vault, "eat/mango.md"),
        "[[eat/apple|‹ Apple]] · [[eat|↑ Restaurants]] · [[eat/apple|Apple ›]]"
    );
}

#[test]
fn walk_sync_holds_an_album_with_an_unreadable_member() {
    let temp = TempDir::new("album-sync-walk-held");
    let vault = fixture(&temp, false);
    let held_member_before = fs::read(vault.join("eat/one.md")).unwrap();
    let unreadable = b"---\ntitle: \xff\n---\n";
    fs::write(vault.join("eat/unreadable.md"), unreadable).unwrap();
    fs::create_dir_all(vault.join("movies")).expect("movies folder");
    write(
        &vault,
        "movies.md",
        "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Films.\nrecord:\n  noun: movie\n---\n\n# Movies\n",
    );
    write(
        &vault,
        "movies/film.md",
        &RECORD
            .replace("[[eat]]", "[[movies]]")
            .replace("title: One", "title: Film"),
    );
    commit_all(&vault, "add unreadable and healthy albums");

    let listed = run(&vault, &temp, &["list", "-f", "json"]);
    let payload = json(&listed);
    let held = payload["albums"]
        .as_array()
        .unwrap()
        .iter()
        .find(|album| album["stem"] == "eat")
        .unwrap();
    assert_eq!(held["walk"]["state"], "held");
    assert_eq!(held["walk"]["order"], serde_json::json!([]));

    let sync = run(&vault, &temp, &["sync", "-f", "json"]);
    let payload = json(&sync);
    assert_eq!(
        payload["counts"]["walk_lines"],
        1,
        "{}",
        format_output(&sync)
    );
    assert_eq!(
        fs::read(vault.join("eat/one.md")).unwrap(),
        held_member_before
    );
    assert_eq!(
        fs::read(vault.join("eat/unreadable.md")).unwrap(),
        unreadable
    );
    assert_eq!(walk_line(&vault, "movies/film.md"), "[[movies|↑ Movies]]");
    assert!(changed_paths(&payload).contains(&"movies/film.md".to_owned()));
    assert!(!changed_paths(&payload).contains(&"eat/one.md".to_owned()));
}

#[test]
fn damaged_album_stays_unchanged_while_healthy_indexes_commit() {
    let temp = TempDir::new("album-sync-partial");
    let vault = fixture(&temp, true);
    let broken_before = fs::read(vault.join("broken.md")).unwrap();

    let output = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["commit"]["subject"], "albums: sync (4 notes)");
    assert_eq!(
        changed_paths(&payload),
        ["body.md", "broken/record.md", "eat.md", "eat/one.md"]
    );
    assert_eq!(payload["counts"]["walk_lines"], 2);
    let broken = payload["albums"]
        .as_array()
        .unwrap()
        .iter()
        .find(|album| album["stem"] == "broken")
        .unwrap();
    assert_eq!(broken["records"], 1);
    assert_eq!(broken["index"]["state"], "damaged");
    assert_eq!(fs::read(vault.join("broken.md")).unwrap(), broken_before);
    assert!(vault.join("eat.md").exists());
}

#[test]
fn hand_edited_and_duplicate_index_regions_are_repaired() {
    let temp = TempDir::new("album-sync-edited");
    let vault = fixture(&temp, false);
    let stale = format!(
        "{ALBUM}\n## Records\n\n> [!records] stale\n> - old\n\n## Records\n\n> [!records] duplicate\n> - old\n"
    );
    write(&vault, "eat.md", &stale);
    commit_all(&vault, "hand edit records index");

    let output = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(changed_paths(&payload), ["body.md", "eat.md", "eat/one.md"]);
    assert_eq!(payload["counts"]["walk_lines"], 1);
    assert_eq!(payload["albums"][0]["index"]["state"], "current");
    assert_eq!(payload["albums"][0]["walk"]["state"], "current");
    let repaired = fs::read_to_string(vault.join("eat.md")).unwrap();
    assert_eq!(repaired.matches("> [!records]").count(), 1, "{repaired}");
    assert_eq!(repaired.matches("## Records").count(), 1, "{repaired}");
    assert!(repaired.contains("> [!records] 1 restaurant"), "{repaired}");
}

#[test]
fn grouped_sync_orders_walk_lines_and_is_idempotent() {
    let temp = TempDir::new("album-sync-grouped");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    fs::create_dir_all(vault.join("zettel")).expect("zettel folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(
        &vault,
        "zettel.md",
        "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Notes.\nwalk_by: section\nrecord:\n  noun: note\n  fields:\n    section:\n      values: {intro: Intro, body: Body}\n    status:\n      values: {open: Open, done: Done}\n---\n\n# Zettel\n",
    );
    write(
        &vault,
        "zettel/zeta.md",
        "---\ntype: [[record]]\nparent: \"[[zettel]]\"\ntitle: Zeta\nsection: intro\nstatus: done\n---\n",
    );
    write(
        &vault,
        "zettel/alpha.md",
        "---\ntype: [[record]]\nparent: \"[[zettel]]\"\ntitle: Alpha\nsection: body\nstatus: open\n---\n",
    );
    write(
        &vault,
        "zettel/beta.md",
        "---\ntype: [[record]]\nparent: \"[[zettel]]\"\ntitle: Beta\nsection: body\nstatus: done\n---\n",
    );
    commit_all(&vault, "grouped walk fixture");

    let first = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(first.status.code(), Some(0), "{}", format_output(&first));
    let payload = json(&first);
    assert_eq!(payload["ok"], true);
    let album = &payload["albums"][0];
    assert_eq!(album["walk_by"], "section");
    assert_eq!(
        album["walk"]["order"],
        serde_json::json!(["zeta", "alpha", "beta"])
    );
    assert_eq!(album["walk"]["state"], "current");
    assert_eq!(album["walk"]["groups"][0]["value"], "intro");
    assert_eq!(album["walk"]["groups"][0]["head"]["stem"], "zeta");
    assert_eq!(album["walk"]["groups"][1]["value"], "body");
    assert_eq!(album["walk"]["groups"][1]["head"]["stem"], "alpha");
    assert_eq!(walk_line(&vault, "zettel/zeta.md"), "[[zettel/beta|‹ Beta]] · [[zettel|↑ Zettel]] · [[zettel/alpha|Alpha ›]]");
    assert_eq!(
        walk_line(&vault, "zettel/alpha.md"),
        "[[zettel/zeta|‹ Zeta]] · [[zettel|↑ Zettel]] · [[zettel/beta|Beta ›]]"
    );
    assert_eq!(walk_line(&vault, "zettel/beta.md"), "[[zettel/alpha|‹ Alpha]] · [[zettel|↑ Zettel]] · [[zettel/zeta|Zeta ›]]");

    let before = head(&vault);
    let second = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(second.status.code(), Some(0), "{}", format_output(&second));
    let again = json(&second);
    assert_eq!(again["ok"], true);
    assert!(changed_paths(&again).is_empty(), "{again}");
    assert_eq!(head(&vault), before);
}

#[test]
fn index_group_by_heads_the_index_in_walk_order_and_is_idempotent() {
    let temp = TempDir::new("album-sync-index-group");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    fs::create_dir_all(vault.join("zettel")).expect("zettel folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(
        &vault,
        "zettel.md",
        "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Notes.\nwalk_by: section\nindex_group_by: section\nrecord:\n  noun: note\n  fields:\n    section:\n      values: {intro: Intro, body: Body}\n    status:\n      values: {open: Open, done: Done}\n---\n\n# Zettel\n",
    );
    for (stem, title, section, status) in [
        ("zeta", "Zeta", "intro", "done"),
        ("alpha", "Alpha", "body", "open"),
        ("beta", "Beta", "body", "done"),
    ] {
        write(
            &vault,
            &format!("zettel/{stem}.md"),
            &format!(
                "---\ntype: [[record]]\nparent: \"[[zettel]]\"\ntitle: {title}\nsection: {section}\nstatus: {status}\n---\n"
            ),
        );
    }
    commit_all(&vault, "index group fixture");

    let first = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(first.status.code(), Some(0), "{}", format_output(&first));
    let payload = json(&first);
    assert_eq!(payload["ok"], true);
    let album = &payload["albums"][0];
    assert_eq!(album["index_group_by"], "section");
    // The default facets now carry status, the old heading field.
    assert_eq!(album["index_facets"], serde_json::json!(["status"]));
    // The report's own groups stay on status.
    assert_eq!(album["group_field"], "status");
    assert_eq!(album["groups"][0]["value"], "open");

    let album_text = fs::read_to_string(vault.join("zettel.md")).unwrap();
    let callout: Vec<&str> = album_text
        .lines()
        .skip_while(|line| !line.starts_with("> [!records]"))
        .take_while(|line| line.starts_with('>'))
        .collect();
    assert_eq!(
        callout,
        [
            "> [!records] 3 notes · 1 open · 2 done",
            ">",
            "> - **Intro** · 1",
            ">   - [[zettel/zeta|Zeta]] — Done",
            "> - **Body** · 2",
            ">   - [[zettel/alpha|Alpha]] — Open",
            ">   - [[zettel/beta|Beta]] — Done",
        ],
        "{album_text}"
    );

    // With walk_by naming the same field, the index order is the ]n walk,
    // unless a `prose:` block gives the index a story to follow.
    let index_order: Vec<String> = callout
        .iter()
        .filter_map(|line| line.split("[[zettel/").nth(1))
        .filter_map(|rest| rest.split('|').next())
        .map(str::to_owned)
        .collect();
    assert_eq!(
        album["walk"]["order"],
        serde_json::json!(index_order),
        "{payload}"
    );

    let before = head(&vault);
    let second = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(second.status.code(), Some(0), "{}", format_output(&second));
    let again = json(&second);
    assert_eq!(again["ok"], true);
    assert!(changed_paths(&again).is_empty(), "{again}");
    assert_eq!(head(&vault), before);
}

#[test]
fn nightly_continues_after_album_failure_and_publishes_healthy_indexes() {
    let temp = TempDir::new("album-nightly");
    let vault = fixture(&temp, true);
    // Put an invalid album schema in the vault; nightly reports this step as
    // failed but still runs its final publish step.
    let home = temp.path().join("home-dir");
    fs::create_dir_all(&home).expect("home");
    let mut command = bob_command();
    command
        .arg("nightly")
        .env("BOB_DIR", &vault)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&temp))
        .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(&temp))
        .env("HOME", home)
        .env("HOSTNAME", "Athena Test")
        .env("XDG_CACHE_HOME", temp.path().join("cache"));
    let output = command.output().expect("run nightly");
    let text = format_output(&output);
    assert_ne!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("step 8/11 · notebooks"), "{text}");
    assert!(text.contains("step 9/11 · albums"), "{text}");
    assert!(text.contains("step 10/11 · records"), "{text}");
    assert!(text.contains("step 11/11 · vault-sync"), "{text}");
    assert!(text.contains("albums failed"), "{text}");
    assert_eq!(
        stdout(&git_in(&vault, ["rev-parse", "origin/master"])).trim(),
        head(&vault),
        "nightly's final vault-sync still publishes the healthy album index"
    );
    let body = fs::read_to_string(vault.join("body.md")).unwrap();
    assert!(body.contains("> [!albums]"), "{body}");
    let record = fs::read_to_string(vault.join("eat/one.md")).unwrap();
    assert!(record.contains("[[eat|↑ Restaurants]]"), "{record}");
    assert!(
        stdout(&git_in(
            &vault,
            ["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"],
        ))
        .contains("body.md"),
        "nightly also published the owner catalog"
    );
}

#[test]
fn reparenting_updates_both_owner_catalogs_in_one_commit() {
    let temp = TempDir::new("album-sync-reparent");
    let vault = fixture(&temp, false);
    write(&vault, "mind.md", "---\ntype: [[area]]\n---\n\n# Mind\n");
    commit_all(&vault, "add mind");
    assert_eq!(run(&vault, &temp, &["sync"]).status.code(), Some(0));

    let eat = fs::read_to_string(vault.join("eat.md")).unwrap();
    write(&vault, "eat.md", &eat.replace("[[body]]", "[[mind]]"));
    commit_all(&vault, "reparent eat");
    let output = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(changed_paths(&payload), ["body.md", "mind.md"]);
    let body = fs::read_to_string(vault.join("body.md")).unwrap();
    assert!(!body.contains("> [!albums]"), "{body}");
    let mind = fs::read_to_string(vault.join("mind.md")).unwrap();
    assert!(mind.contains("[[eat|Restaurants]]"), "{mind}");
}

#[test]
fn catalog_only_changes_commit_without_touching_indexes() {
    let temp = TempDir::new("album-sync-catalog-only");
    let vault = fixture(&temp, false);
    assert_eq!(run(&vault, &temp, &["sync"]).status.code(), Some(0));
    let eat_before = fs::read(vault.join("eat.md")).unwrap();
    write(
        &vault,
        "body.md",
        "---\ntype: [[area]]\n---\n\n# Body\n\n## Albums\n\n> [!albums]\n>\n> - stale\n",
    );
    commit_all(&vault, "stale catalog");

    let output = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(changed_paths(&payload), ["body.md"]);
    assert_eq!(payload["catalogs"][0]["state"], "current");
    assert_eq!(fs::read(vault.join("eat.md")).unwrap(), eat_before);
    let body = fs::read_to_string(vault.join("body.md")).unwrap();
    assert!(body.contains("[[eat|Restaurants]]"), "{body}");
}

#[test]
fn damaged_host_catalog_is_skipped_while_healthy_hosts_commit() {
    let temp = TempDir::new("album-sync-damaged-host");
    let vault = fixture(&temp, false);
    write(&vault, "mind.md", "---\ntype: [[area]]\n---\n\n# Mind\n");
    write(
        &vault,
        "movies.md",
        "---\ntype: [[album]]\nparent: \"[[mind]]\"\nsummary: Films.\nrecord:\n  noun: movie\n---\n\n# Movies\n",
    );
    write(
        &vault,
        "body.md",
        "---\ntype: [[area]]\n---\n\n# Body\n\n## Albums\n\n> [!albums\n> - partial\n",
    );
    commit_all(&vault, "damage body catalog");

    let damaged_before = fs::read(vault.join("body.md")).unwrap();
    let output = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(fs::read(vault.join("body.md")).unwrap(), damaged_before);
    let catalogs = payload["catalogs"].as_array().unwrap();
    let body = catalogs
        .iter()
        .find(|catalog| catalog["path"] == "body.md")
        .unwrap();
    assert_eq!(body["state"], "damaged");
    assert_eq!(body["issues"][0]["code"], "album_catalog_damaged");
    let changed = changed_paths(&payload);
    assert!(changed.contains(&"eat.md".to_owned()), "{changed:?}");
    assert!(changed.contains(&"mind.md".to_owned()), "{changed:?}");
    assert!(!changed.contains(&"body.md".to_owned()), "{changed:?}");
    let mind = fs::read_to_string(vault.join("mind.md")).unwrap();
    assert!(mind.contains("[[movies|Movies]]"), "{mind}");
}

#[test]
fn capture_cannot_target_the_generated_albums_section() {
    let temp = TempDir::new("album-capture-protect");
    let vault = fixture(&temp, false);
    write(
        &vault,
        "body.md",
        "---\ntype: [[area]]\n---\n\n# Body\n\n## Albums\n\n> [!albums]\n>\n> - 🍽️ **[[eat|Restaurants]]** — Places.\n\n## Ideas\n\n- keep\n",
    );
    commit_all(&vault, "seed catalog");
    let before = fs::read_to_string(vault.join("body.md")).unwrap();

    for target in ["@body#albums", "@body#album", "@body#Albums", "@body#al"] {
        let mut command = bob_command();
        command
            .arg("capture")
            .arg(format!("an idea {target}"))
            .env("BOB_DIR", &vault)
            .env("BOB_NOW", "2026-11-09")
            .env("NO_COLOR", "1");
        let output = command.output().unwrap();
        assert!(
            !output.status.success(),
            "{target}: {}",
            format_output(&output)
        );
        let text = format_output(&output);
        assert!(text.contains("generated album catalog"), "{target}: {text}");
        assert!(
            text.contains("albums_section_generated")
                || text.contains("generated album catalog"),
            "{target}: {text}"
        );
        assert_eq!(
            fs::read_to_string(vault.join("body.md")).unwrap(),
            before,
            "{target} wrote nothing"
        );
    }

    let mut dry = bob_command();
    dry.arg("capture")
        .arg("--dry-run")
        .arg("an idea @body#albums")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-11-09")
        .env("NO_COLOR", "1");
    let dry_output = dry.output().unwrap();
    assert!(
        !dry_output.status.success(),
        "{}",
        format_output(&dry_output)
    );
    assert_eq!(fs::read_to_string(vault.join("body.md")).unwrap(), before);

    let mut neighbor = bob_command();
    neighbor
        .arg("capture")
        .arg("an idea @body#Ideas")
        .env("BOB_DIR", &vault)
        .env("BOB_NOW", "2026-11-09")
        .env("NO_COLOR", "1");
    let neighbor_output = neighbor.output().unwrap();
    assert!(
        neighbor_output.status.success(),
        "{}",
        format_output(&neighbor_output)
    );
    let after = fs::read_to_string(vault.join("body.md")).unwrap();
    assert!(after.contains("- an idea"), "{after}");
    assert!(after.contains("> [!albums]"), "{after}");

    let draft = "@body#";
    let complete = bob_command()
        .arg("capture-complete")
        .arg("-b")
        .arg(&vault)
        .arg("-c")
        .arg(draft.len().to_string())
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(draft)
        .env("XDG_CACHE_HOME", temp.path().join("cache"))
        .output()
        .expect("capture-complete");
    assert_eq!(
        complete.status.code(),
        Some(0),
        "{}",
        format_output(&complete)
    );
    let payload: Value =
        serde_json::from_str(stdout(&complete).trim()).expect("json");
    let labels = payload["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| {
            row["title"]
                .as_str()
                .or_else(|| row["replacement"].as_str())
                .or_else(|| row["label"].as_str())
        })
        .collect::<Vec<_>>();
    assert!(
        !labels
            .iter()
            .any(|label| label.to_lowercase().contains("albums")),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|label| label.contains("Ideas")),
        "{labels:?}"
    );
}

#[test]
fn numbered_field_numbers_its_pages_and_reports_capability() {
    let temp = TempDir::new("album-track-numbered");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(
        &vault,
        "eat.md",
        concat!(
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places.\n",
            "record:\n  noun: restaurant\n  label: Restaurant\n  plural: restaurants\n",
            "  fields:\n",
            "    status:\n      label: Status\n      numbered: true\n",
            "      values: {to_try: To try, liked: Liked}\n",
            "    category:\n      label: Category\n",
            "      values: {coffee: Coffee}\n",
            "---\n\n# Restaurants\n",
        ),
    );
    write(
        &vault,
        "eat/one.md",
        "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: One\nstatus: to_try\ncategory: coffee\n---\n",
    );
    write(
        &vault,
        "eat/two.md",
        "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: 1. Introduction\nstatus: to_try\ncategory: coffee\n---\n",
    );
    commit_all(&vault, "numbered fixture");

    let listed = run(&vault, &temp, &["list", "-f", "json"]);
    assert_eq!(listed.status.code(), Some(0), "{}", format_output(&listed));
    let listed_json = json(&listed);
    assert!(
        listed_json["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|capability| capability == "album_track_numbers_v1"),
        "capability: {listed_json:?}"
    );
    let fields = listed_json["albums"][0]["tracks"]["fields"]
        .as_array()
        .expect("track fields")
        .clone();
    let status = fields
        .iter()
        .find(|field| field["key"] == "status")
        .expect("status field");
    let category = fields
        .iter()
        .find(|field| field["key"] == "category")
        .expect("category field");
    assert_eq!(status["numbered"], true, "{fields:?}");
    assert_eq!(category["numbered"], false, "{fields:?}");

    let synced = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(synced.status.code(), Some(0), "{}", format_output(&synced));
    let payload = json(&synced);
    assert!(
        payload["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|capability| capability == "album_track_numbers_v1"),
        "sync capability: {payload:?}"
    );
    let status_page =
        fs::read_to_string(vault.join("eat/tracks/status/to_try.md"))
            .expect("numbered track page");
    assert!(
        status_page.contains("section_numbers: true\n"),
        "{status_page}"
    );
    assert!(
        status_page.contains("\n## 1. 1\\. Introduction\n"),
        "{status_page}"
    );
    assert!(status_page.contains("\n## 2. One\n"), "{status_page}");
    let category_page =
        fs::read_to_string(vault.join("eat/tracks/category/coffee.md"))
            .expect("unnumbered track page");
    assert!(
        !category_page.contains("section_numbers:"),
        "{category_page}"
    );
    assert!(category_page.contains("\n## One\n"), "{category_page}");

    // Second sync is a no-op: numbers are a pure function of inputs.
    let again = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(again.status.code(), Some(0), "{}", format_output(&again));
    assert_eq!(json(&again)["changed"], serde_json::json!([]));
}

#[test]
fn numbered_on_text_field_holds_album_with_diagnostic() {
    let temp = TempDir::new("album-track-numbered-invalid");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    fs::create_dir_all(vault.join("eat")).expect("eat folder");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(
        &vault,
        "eat.md",
        concat!(
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places.\n",
            "record:\n  noun: restaurant\n  fields:\n",
            "    note:\n      numbered: true\n",
            "    status:\n      values: {to_try: To try}\n",
            "---\n\n# Restaurants\n",
        ),
    );
    write(
        &vault,
        "eat/one.md",
        "---\ntype: [[record]]\nparent: \"[[eat]]\"\ntitle: One\nstatus: to_try\n---\n",
    );
    commit_all(&vault, "invalid numbered fixture");

    let listed = run(&vault, &temp, &["list", "-f", "json"]);
    assert_eq!(listed.status.code(), Some(0), "{}", format_output(&listed));
    let listed_json = json(&listed);
    let issues = listed_json["albums"][0]["issues"]
        .as_array()
        .expect("issues");
    assert!(
        issues.iter().any(|issue| issue["message"]
            .as_str()
            .unwrap_or("")
            .contains("numbered is only valid")),
        "{issues:?}"
    );
}

#[test]
fn root_album_sync_writes_preorder_walk_lines_and_keeps_root_and_area_catalogs_clean(
) {
    let temp = TempDir::new("album-sync-root-album");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    fs::create_dir_all(vault.join("journal")).expect("journal dir");
    fs::create_dir_all(vault.join("workouts")).expect("workouts dir");
    // Root tagged [[area]] intentionally verifies root.md never receives ## Albums.
    write(&vault, "root.md", "---\ntype: [[area]]\n---\n\n# Root\n");
    write(&vault, "body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
    write(
        &vault,
        "health.md",
        "---\ntype: [[area]]\nparent: \"[[body]]\"\n---\n\n# Health\n",
    );
    write(
        &vault,
        "workouts.md",
        "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Workouts.\nrecord:\n  noun: workout\n  label: Workout\n  fields:\n    kind:\n      values:\n        lift: Lift\n---\n\n# Workouts\n",
    );
    write(
        &vault,
        "journal.md",
        concat!(
            "---\n",
            "type: [[album]]\n",
            "parent: \"[[root]]\"\n",
            "summary: Cross-area journal.\n",
            "record:\n",
            "  noun: entry\n",
            "  label: Entry\n",
            "  fields:\n",
            "    area:\n",
            "      required: true\n",
            "      values: area\n",
            "    status:\n",
            "      values:\n",
            "        open: Open\n",
            "        done: Done\n",
            "---\n\n",
            "# Journal\n",
        ),
    );
    write(
        &vault,
        "journal/h1.md",
        "---\nparent: \"[[journal]]\"\ntype: \"[[record]]\"\ntitle: H1 Alpha\narea: \"[[health]]\"\nstatus: done\ncreated: 2026-04-02\n---\n",
    );
    write(
        &vault,
        "journal/b1.md",
        "---\nparent: \"[[journal]]\"\ntype: \"[[record]]\"\ntitle: B1 Beta\narea: \"[[body]]\"\nstatus: open\ncreated: 2026-04-03\n---\n",
    );
    write(
        &vault,
        "journal/b2.md",
        "---\nparent: \"[[journal]]\"\ntype: \"[[record]]\"\ntitle: B2 Gamma\narea: \"[[body]]\"\nstatus: open\ncreated: 2026-04-01\n---\n",
    );
    write(
        &vault,
        "journal/loose.md",
        "---\nparent: \"[[journal]]\"\ntype: \"[[record]]\"\ntitle: Unlinked Note\nstatus: open\ncreated: 2026-04-04\n---\n",
    );
    commit_all(&vault, "root album sync fixture");

    let sync_out = run(&vault, &temp, &["sync", "-f", "json"]);
    assert_eq!(
        sync_out.status.code(),
        Some(0),
        "{}",
        format_output(&sync_out)
    );

    let journal_md = fs::read_to_string(vault.join("journal.md")).unwrap();
    assert!(journal_md.contains("[!records]"), "{journal_md}");

    let b1_md = fs::read_to_string(vault.join("journal/b1.md")).unwrap();
    let b2_md = fs::read_to_string(vault.join("journal/b2.md")).unwrap();
    let h1_md = fs::read_to_string(vault.join("journal/h1.md")).unwrap();
    let loose_md = fs::read_to_string(vault.join("journal/loose.md")).unwrap();
    assert!(b1_md.contains("[[journal|↑ Journal]]"), "{b1_md}");
    assert!(b1_md.contains("[[journal/b2|B2 Gamma ›]]"), "{b1_md}");
    assert!(b2_md.contains("[[journal/b1|‹ B1 Beta]]"), "{b2_md}");
    assert!(b2_md.contains("[[journal/h1|H1 Alpha ›]]"), "{b2_md}");
    assert!(h1_md.contains("[[journal/b2|‹ B2 Gamma]]"), "{h1_md}");
    assert!(
        h1_md.contains("[[journal/loose|Unlinked Note ›]]"),
        "{h1_md}"
    );
    assert!(loose_md.contains("[[journal/h1|‹ H1 Alpha]]"), "{loose_md}");

    let root_md = fs::read_to_string(vault.join("root.md")).unwrap();
    assert!(
        !root_md.contains("## Albums"),
        "root.md must never receive a ## Albums catalog:\n{root_md}"
    );
    let body_md = fs::read_to_string(vault.join("body.md")).unwrap();
    assert!(body_md.contains("## Albums"), "{body_md}");
    assert!(body_md.contains("[[workouts|Workouts]]"), "{body_md}");
    assert!(
        !body_md.contains("[[journal"),
        "area note must never receive root-album rows:\n{body_md}"
    );
}
