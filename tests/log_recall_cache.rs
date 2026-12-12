//! Log Recall reads Bob's clock and follows the shared vault-cache rules.
//!
//! Every case runs the real binary, so the clock, the cache bypass, and the
//! read-only completion path are the ones Bob's clients see.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Output,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::Utc;
use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");
const NAMESPACE: &str = "log-recall-facts";
const LIST: [&str; 4] = ["logs", "list", "-f", "json"];

/// One legacy Schedule entry whose only date is far in the future, one Work
/// phrase, and one Gap Note.
fn seed(harness: &Harness) -> PathBuf {
    let task = harness.write(
        "task.md",
        concat!(
            "- [ ] #task Ship it ^ship\n",
            "  - 🗓️ **SCHEDULE LOG**\n",
            "    - *2099-01-01* — Waiting on parts\n",
            "    - *2026-07-01 → 2026-07-03* — Moved up\n",
            "  - 🛠️ **WORK LOG**\n",
            "    - *2026-07-09 09:00* — auth retry\n",
            "    - *2026-07-08* — auth cleanup\n",
        ),
    );
    let daily = harness
        .write("2026/20260709.md", "## Gaps\n\n- **0845** Take a walk\n");
    let plain = harness.write("plain.md", "# Nothing to recall\n");
    for path in [&task, &daily, &plain] {
        harness.age_file(path);
    }
    task
}

fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn at(harness: &Harness, now: &str, args: &[&str], bypass: bool) -> Output {
    let mut command = harness.command(Path::new(BOB_BIN), args, bypass);
    command.env("BOB_NOW", now);
    success(command.output().expect("run bob"))
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("JSON output")
}

fn phrase<'a>(report: &'a Value, kind: &str, key: &str) -> &'a Value {
    report["logs"]
        .as_array()
        .expect("logs")
        .iter()
        .find(|log| log["kind"] == kind)
        .and_then(|log| log["phrases"].as_array())
        .and_then(|rows| rows.iter().find(|row| row["key"] == key))
        .unwrap_or_else(|| panic!("missing {kind} phrase {key}: {report}"))
}

fn schedule_last_used(output: &Output) -> String {
    phrase(&json(output), "schedule", "waiting on parts")["last_used"]
        .as_str()
        .expect("last_used")
        .to_string()
}

fn work_args(draft: &str) -> Vec<String> {
    vec![
        "capture-complete".into(),
        "--cursor".into(),
        draft.len().to_string(),
        "--format".into(),
        "json".into(),
        "--".into(),
        draft.into(),
    ]
}

/// Work phrases offered to one capture keystroke.
fn work_texts(harness: &Harness, now: &str, bypass: bool) -> Vec<String> {
    let args = work_args("x auth");
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    json(&at(harness, now, &args, bypass))["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|row| row["text"].as_str().expect("text").to_string())
        .collect()
}

fn complete_gap_note(harness: &Harness, bypass: bool) -> Output {
    let mut command = harness.command(
        Path::new(BOB_BIN),
        &[
            "__complete",
            "zsh",
            "--protocol",
            "1",
            "--",
            "bob",
            "gaps",
            "note",
            "--",
            "",
        ],
        bypass,
    );
    command.env("BOB_COMPLETE_DEADLINE_MS", "20000");
    success(command.output().expect("run bob __complete"))
}

fn cache_root(harness: &Harness) -> PathBuf {
    harness
        .cache_file(NAMESPACE)
        .ancestors()
        .nth(3)
        .expect("bob-cli cache directory")
        .to_path_buf()
}

/// Every cache entry with its bytes and modification time.
fn cache_tree(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    fn walk(
        directory: &Path,
        tree: &mut BTreeMap<PathBuf, (Vec<u8>, SystemTime)>,
    ) {
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        for entry in entries.map(Result::unwrap) {
            let metadata = entry.metadata().unwrap();
            let bytes = if metadata.is_dir() {
                walk(&entry.path(), tree);
                Vec::new()
            } else {
                fs::read(entry.path()).unwrap()
            };
            tree.insert(entry.path(), (bytes, metadata.modified().unwrap()));
        }
    }
    let mut tree = BTreeMap::new();
    walk(root, &mut tree);
    tree
}

fn snapshot_files(harness: &Harness) -> Vec<PathBuf> {
    cache_tree(&cache_root(harness).join("log-history"))
        .into_keys()
        .filter(|path| path.extension() == Some(OsStr::new("json")))
        .collect()
}

fn only_snapshot(harness: &Harness) -> PathBuf {
    let mut files = snapshot_files(harness);
    assert_eq!(files.len(), 1, "{files:?}");
    files.remove(0)
}

/// Replace one Work phrase in the published snapshot and mark it just
/// scanned, so a later read of the sentinel proves the snapshot was used.
fn poison_snapshot(harness: &Harness) {
    let path = only_snapshot(harness);
    let mut snapshot: Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    snapshot["catalog"]["phrases"]["work"][0]["text"] = "SENTINEL".into();
    snapshot["catalog"]["scanned_unix"] = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .into();
    fs::write(&path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
}

#[test]
fn bobs_midnight_moves_the_schedule_cap_without_a_note_edit() {
    let harness = Harness::new();
    let note = seed(&harness);
    let before = fs::read(&note).unwrap();

    let late = at(&harness, "2026-07-10 23:59:00", &LIST, false);
    assert_eq!(schedule_last_used(&late), "2026-07-10");
    let facts = harness.cache_file(NAMESPACE);
    let facts_before = fs::read(&facts).expect("Log Recall facts");

    let early = at(&harness, "2026-07-11 00:01:00", &LIST, false);
    assert_eq!(schedule_last_used(&early), "2026-07-11");
    // Past legacy transitions and date-only Work entries keep their dates.
    for output in [&late, &early] {
        let report = json(output);
        assert_eq!(
            phrase(&report, "schedule", "moved up")["last_used"],
            "2026-07-01"
        );
        assert_eq!(
            phrase(&report, "work", "auth cleanup")["last_used"],
            "2026-07-08"
        );
    }
    // The stored facts hold no day, so midnight needs no reparse.
    assert_eq!(fs::read(&facts).unwrap(), facts_before);
    assert_eq!(fs::read(&note).unwrap(), before);
}

#[test]
fn configured_timezone_wins_over_the_system_timezone() {
    let harness = Harness::new();
    seed(&harness);
    let config = harness.vault().join("bob.yml");
    // 26 hours ahead of the system zone below: the two dates always differ.
    fs::write(&config, "timezone: Pacific/Kiritimati\n").unwrap();
    let bob_day = || {
        Utc::now()
            .with_timezone(&chrono_tz::Pacific::Kiritimati)
            .format("%Y-%m-%d")
            .to_string()
    };

    for bypass in [false, true] {
        let mut command = harness.command(Path::new(BOB_BIN), &LIST, bypass);
        command
            .env("BOB_CONFIG_FILE", &config)
            .env("TZ", "Etc/GMT+12")
            .env_remove("BOB_NOW");
        let before = bob_day();
        let output = success(command.output().expect("run bob logs list"));
        let after = bob_day();
        let last_used = schedule_last_used(&output);
        assert!(
            last_used == before || last_used == after,
            "{last_used} is not Bob's day ({before} to {after})"
        );
    }
}

#[test]
fn human_ages_count_from_bobs_clock() {
    let harness = Harness::new();
    seed(&harness);
    let human = |now: &str| {
        let args = ["logs", "list", "-l", "work"];
        let output = at(&harness, now, &args, false);
        String::from_utf8(output.stdout).unwrap()
    };
    let age = |text: &str, phrase: &str| {
        text.lines()
            .find(|line| line.ends_with(phrase))
            .unwrap_or_else(|| panic!("missing {phrase}: {text}"))
            .trim_end_matches(phrase)
            .split_once('×')
            .expect("use count")
            .1
            .trim()
            .to_string()
    };
    let same_day = human("2026-07-09 15:00:00");
    assert_eq!(age(&same_day, "auth retry"), "6h ago");
    assert_eq!(age(&same_day, "auth cleanup"), "yesterday");
    let next_day = human("2026-07-10 15:00:00");
    assert_eq!(age(&next_day, "auth retry"), "yesterday");
    assert_eq!(age(&next_day, "auth cleanup"), "2d ago");
}

#[test]
fn keystroke_snapshot_expires_at_bobs_midnight() {
    let harness = Harness::new();
    seed(&harness);
    let day = "2026-07-10 23:59:00";
    assert_eq!(
        work_texts(&harness, day, false),
        ["auth retry", "auth cleanup"]
    );

    poison_snapshot(&harness);
    assert_eq!(
        work_texts(&harness, day, false),
        ["SENTINEL", "auth cleanup"],
        "one day's keystrokes share a recent snapshot"
    );
    assert_eq!(
        work_texts(&harness, "2026-07-11 00:00:00", false),
        ["auth retry", "auth cleanup"],
        "yesterday's snapshot is never reused"
    );
}

#[test]
fn another_build_ignores_the_keystroke_snapshot() {
    let harness = Harness::new();
    seed(&harness);
    let now = "2026-07-10 12:00:00";
    work_texts(&harness, now, false);
    poison_snapshot(&harness);

    let copied = harness.copy_binary(Path::new(BOB_BIN), "bob-copy");
    let args = work_args("x auth");
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let output = success(harness.run(&copied, &args, false));
    assert_eq!(json(&output)["candidates"][0]["text"], "auth retry");
}

#[test]
fn bypass_touches_no_cache_file() {
    let harness = Harness::new();
    seed(&harness);
    let now = "2026-07-10 12:00:00";
    let root = cache_root(&harness);

    let cold = at(&harness, now, &LIST, true);
    let cold_work = work_texts(&harness, now, true);
    complete_gap_note(&harness, true);
    assert!(
        !root.join("log-history").exists(),
        "bypass created the Log Recall cache"
    );
    assert!(!harness.cache_file(NAMESPACE).exists());

    at(&harness, now, &LIST, false);
    poison_snapshot(&harness);
    let legacy = root
        .join("log-history")
        .join(format!("catalog-v3-{}.json", "a".repeat(64)));
    fs::write(&legacy, "{}").unwrap();
    let before = cache_tree(&root.join("log-history"));
    let facts_before = fs::read(harness.cache_file(NAMESPACE)).unwrap();

    assert_same_output(&cold, &at(&harness, now, &LIST, true));
    // The poisoned snapshot is still fresh, and the bypass never reads it.
    assert_eq!(work_texts(&harness, now, true), cold_work);
    complete_gap_note(&harness, true);
    assert_eq!(cache_tree(&root.join("log-history")), before);
    assert_eq!(
        fs::read(harness.cache_file(NAMESPACE)).unwrap(),
        facts_before
    );
}

#[test]
fn cached_and_bypassed_output_match() {
    let harness = Harness::new();
    seed(&harness);
    harness.write("broken.md", b"- [ ] \xff\xfe not UTF-8\n");
    // A copy in the archive is one use, and the first note's spelling wins.
    harness.write(
        "done/task.md",
        concat!(
            "- [x] #task Ship it ^ship\n",
            "  - 🛠️ **WORK LOG**\n",
            "    - *2026-07-09 09:00* — Auth Retry\n",
            "    - *2026-07-09 10:00* — 🎲 rerolled\n",
        ),
    );
    for now in ["2026-07-10 12:00:00", "2026-07-11 08:00:00"] {
        let bypass = at(&harness, now, &LIST, true);
        let cold = at(&harness, now, &LIST, false);
        let warm = at(&harness, now, &LIST, false);
        assert_same_output(&bypass, &cold);
        assert_same_output(&bypass, &warm);
        assert_eq!(
            json(&warm)["warnings"],
            serde_json::json!(["skipping non-UTF8 note broken.md"])
        );
        assert_eq!(
            work_texts(&harness, now, false),
            work_texts(&harness, now, true)
        );
    }
}

#[test]
fn shell_completion_reads_without_writing() {
    let harness = Harness::new();
    seed(&harness);
    let root = cache_root(&harness);

    let cold = complete_gap_note(&harness, false);
    assert!(
        String::from_utf8_lossy(&cold.stdout).contains("Take a walk"),
        "{}",
        String::from_utf8_lossy(&cold.stdout)
    );
    assert!(!root.join("log-history").exists());
    assert!(!harness.cache_file(NAMESPACE).exists());

    success(harness.run(Path::new(BOB_BIN), &LIST, false));
    harness.poison_fact(
        &harness.cache_file(NAMESPACE),
        "2026/20260709.md",
        0,
        "uses.0.text",
        "SENTINEL",
    );
    for snapshot in snapshot_files(&harness) {
        fs::remove_file(snapshot).unwrap();
    }
    let before = cache_tree(&root.join("log-history"));
    let warm = complete_gap_note(&harness, false);
    assert!(
        String::from_utf8_lossy(&warm.stdout).contains("SENTINEL"),
        "{}",
        String::from_utf8_lossy(&warm.stdout)
    );
    assert_eq!(cache_tree(&root.join("log-history")), before);
}

#[test]
fn old_catalogs_and_expired_snapshots_are_swept_by_exact_name() {
    let harness = Harness::new();
    seed(&harness);
    let directory = cache_root(&harness).join("log-history");
    fs::create_dir_all(&directory).unwrap();
    let hash = "0123456789abcdef".repeat(4);
    let old = SystemTime::now() - Duration::from_secs(60 * 60);
    let write = |name: &str, modified: Option<SystemTime>| {
        let path = directory.join(name);
        fs::write(&path, "{}").unwrap();
        if let Some(modified) = modified {
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(modified))
                .unwrap();
        }
        path
    };
    let swept = [
        write(&format!("catalog-v1-{hash}.json"), None),
        write(&format!("catalog-v3-{hash}.json"), Some(old)),
        write(&format!("catalog-v12-{hash}.json"), None),
        write(&format!(".catalog-v3-{hash}.json.42.tmp"), Some(old)),
        write(&format!("snapshot-{hash}.json"), Some(old)),
    ];
    let kept = [
        write("catalog-v3-short.json", Some(old)),
        write(&format!("catalog-v-{hash}.json"), Some(old)),
        write(&format!("catalog-vx-{hash}.json"), Some(old)),
        write(&format!("catalog-v3-{hash}0.json"), Some(old)),
        write(&format!("catalog-v3-{hash}.json.bak"), Some(old)),
        write(&format!("my-catalog-v3-{hash}.json"), Some(old)),
        write(&format!("snapshot-{}.json", "b".repeat(64)), None),
        write("snapshot-notes.json", Some(old)),
        write("notes.json", Some(old)),
    ];
    let folder = directory.join(format!("catalog-v2-{hash}.json"));
    fs::create_dir(&folder).unwrap();

    // Neither the bypass nor shell completion is admitted to write.
    success(harness.run(Path::new(BOB_BIN), &LIST, true));
    complete_gap_note(&harness, false);
    for path in swept.iter().chain(&kept) {
        assert!(path.exists(), "{}", path.display());
    }

    success(harness.run(Path::new(BOB_BIN), &LIST, false));
    for path in &swept {
        assert!(!path.exists(), "kept {}", path.display());
    }
    for path in kept.iter().chain([&folder]) {
        assert!(path.exists(), "swept {}", path.display());
    }
}
