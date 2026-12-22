//! Fixture-driven GMAIL group vectors GM1–GM18
//! (`tests/fixtures/freshness_gmail/vectors.json`, the shared contract in
//! `docs/freshness.md` §10), plus the Rust-only edges of the wording. Each
//! vector becomes a real vault, so the scan, the wire rule, the evaluator,
//! and the queue all run. bob-ledger-tools runs its byte-for-byte copy.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

use chrono::Duration;
use serde_json::{json, Value};

use super::{
    super::{
        scan::{review_rows, scan, Snapshot},
        state::{counts, evaluate, queue, Counts, FreshnessRow, QueueEntry},
    },
    *,
};
use crate::native::env::TestEnvGuard;

const TASKS_SETTINGS: &str = r##"{
  "globalFilter": "#task",
  "taskFormat": "dataview",
  "statusSettings": {
    "coreStatuses": [
      {"symbol": " ", "name": "Todo", "nextStatusSymbol": "x", "type": "TODO"},
      {"symbol": "x", "name": "Done", "nextStatusSymbol": " ", "type": "DONE"}
    ],
    "customStatuses": [
      {"symbol": "/", "name": "In Progress", "nextStatusSymbol": "x", "type": "IN_PROGRESS"},
      {"symbol": "*", "name": "Next", "nextStatusSymbol": "x", "type": "ON_HOLD"},
      {"symbol": "?", "name": "Blocked", "nextStatusSymbol": " ", "type": "ON_HOLD"}
    ]
  }
}"##;

/// One vector as a vault on disk, scanned with the fixture's clock.
struct Case {
    _dir: tempfile::TempDir,
    _env: TestEnvGuard,
    snapshot: Snapshot,
}

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/freshness_gmail/vectors.json");
    let text = fs::read_to_string(path).expect("read GMAIL fixture");
    serde_json::from_str(&text).expect("parse GMAIL fixture")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("string")
}

fn write(path: PathBuf, contents: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
    fs::write(path, contents).expect("write");
}

/// Frontmatter with every value quoted: a JSON string is a YAML string.
fn note(fields: &Value) -> String {
    let fields: String = fields
        .as_object()
        .expect("note fields")
        .iter()
        .map(|(key, value)| format!("{key}: {value}\n"))
        .collect();
    format!("---\n{fields}---\nbody\n")
}

impl Case {
    fn new(defaults: &Value, vector: &Value) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = dir.path().join("vault");
        write(
            vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
            TASKS_SETTINGS,
        );
        for notes in [&defaults["notes"], &vector["notes"]] {
            for (path, fields) in notes.as_object().into_iter().flatten() {
                write(vault.join(path), &note(fields));
            }
        }

        let mut files: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut planned = String::new();
        for row in vector["rows"].as_array().expect("rows") {
            let path = text(&row["path"]);
            let line = row["line"].as_u64().expect("line") as usize;
            let lines = files.entry(path).or_default();
            assert!(lines.len() < line, "{path}:{line} overlaps");
            lines.resize(line - 1, "");
            lines.push(text(&row["text"]));
            for child in row["children"].as_array().into_iter().flatten() {
                lines.push(text(child));
            }
            if row["today"] == true {
                let (_, id) = text(&row["text"]).rsplit_once('^').expect("id");
                let stem = path.trim_end_matches(".md");
                planned.push_str(&format!("    - [[{stem}#^{id}]]\n"));
            }
        }
        for (path, lines) in files {
            write(vault.join(path), &(lines.join("\n") + "\n"));
        }
        let day = dir.path().join("vault/2026/20261222.md");
        write(
            day.clone(),
            &format!("## Pomodoros\n\n- [ ] (0900-0930) — WORK\n{planned}"),
        );

        let config = dir.path().join("bob.yml");
        let yaml = vector["config"].as_str().unwrap_or("");
        let zone = text(&defaults["timezone"]);
        write(config.clone(), &format!("timezone: {zone}\n{yaml}"));
        let env = TestEnvGuard::set(&[
            ("BOB_NOW", Some(OsStr::new(text(&defaults["now"])))),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_DAY_FILE", Some(day.as_os_str())),
            ("BOB_NO_CACHE", Some(OsStr::new("1"))),
        ]);
        let snapshot = scan(&vault)
            .unwrap_or_else(|_| panic!("{}: scan", text(&vector["id"])));
        assert_eq!(snapshot.today.to_string(), text(&defaults["today"]));
        Self {
            _dir: dir,
            _env: env,
            snapshot,
        }
    }

    fn rows(&self) -> Vec<FreshnessRow> {
        review_rows(&self.snapshot).rows
    }

    fn queue(&self, rows: &[FreshnessRow]) -> Vec<QueueEntry> {
        queue(rows, self.snapshot.today, &self.snapshot.config)
    }

    fn counts(&self, rows: &[FreshnessRow]) -> Counts {
        counts(rows, self.snapshot.today, &self.snapshot.config)
    }
}

fn key(entry: &QueueEntry) -> String {
    format!("{}:{}", entry.path, entry.line)
}

#[test]
fn gmail_vectors_match_rust() {
    let fixture = fixture();
    let vectors = fixture["cases"].as_array().expect("cases");
    assert!(!vectors.is_empty(), "fixture must carry vectors");
    for vector in vectors {
        let id = text(&vector["id"]);
        let case = Case::new(&fixture["defaults"], vector);
        let snapshot = &case.snapshot;
        let now = bob_env::local_datetime_to_utc(snapshot.now).expect("clock");
        let rows = case.rows();

        let mut order = Vec::new();
        let mut actual = serde_json::Map::new();
        for entry in case.queue(&rows) {
            let row = rows
                .iter()
                .find(|row| row.path == entry.path && row.line == entry.line)
                .expect("queued row");
            let evaluated = evaluate(row, snapshot.today, &snapshot.config);
            assert_eq!(evaluated.mail, entry.mail, "{id}: {}", key(&entry));
            let mut got = json!({
                "tier": entry.tier.as_str(),
                "decide": evaluated.decide,
            });
            if let Some(mail) = &entry.mail {
                got["base_tier"] = json!(entry.base_tier.as_str());
                got["mail"] = json!({
                    "note": mail.wire.note,
                    "who": mail.wire.who,
                    "turn_since": mail.wire.turn_since,
                    "reply": mail.reason == MailReason::Replied,
                });
                let words = phrase(&evaluated, &row.tags, snapshot.today, now);
                got["words"] = json!(words.join(" · "));
            } else {
                assert_eq!(entry.base_tier, entry.tier, "{id}");
            }
            order.push(key(&entry));
            actual.insert(key(&entry), got);
        }
        assert_eq!(json!(order), vector["order"], "{id}: order");
        assert_eq!(Value::Object(actual), vector["expect"], "{id}");

        let Some(expected) = vector["counts"].as_object() else {
            continue;
        };
        let counts = case.counts(&rows);
        let actual = json!({
            "due": counts.due,
            "new": counts.new,
            "resurfaced": counts.resurfaced,
            "rotten": counts.rotten,
            "next_due": counts.next_due,
            "gmail_due": counts.gmail_due,
            "walk": counts.walk,
        });
        assert_eq!(actual, json!(expected), "{id}: counts");
    }
}

/// GMAIL regroups and never adds: without its wires every vector walks the
/// same rows, due for the same reasons, with the same answers.
#[test]
fn turning_the_overlay_off_changes_only_the_group() {
    let fixture = fixture();
    let mut moved = 0;
    for vector in fixture["cases"].as_array().expect("cases") {
        let id = text(&vector["id"]);
        let case = Case::new(&fixture["defaults"], vector);
        let on = case.rows();
        let mut off = on.clone();
        off.iter_mut().for_each(|row| row.mail.clear());

        for (with, without) in on.iter().zip(&off) {
            let today = case.snapshot.today;
            let with = evaluate(with, today, &case.snapshot.config);
            let mut without = evaluate(without, today, &case.snapshot.config);
            assert_eq!(with.base_tier, without.tier, "{id}");
            moved += u32::from(with.tier != without.tier);
            without.tier = with.tier;
            without.mail = with.mail.clone();
            assert_eq!(with, without, "{id}: only `tier` and `mail` differ");
        }

        let sorted = |rows: &[FreshnessRow]| {
            let mut keys: Vec<String> =
                case.queue(rows).iter().map(key).collect();
            keys.sort();
            keys
        };
        assert_eq!(sorted(&on), sorted(&off), "{id}: queue members");

        let (with, mut without) = (case.counts(&on), case.counts(&off));
        assert_eq!(without.gmail_due, 0, "{id}");
        // The tier histogram and its three mirrors are the only counts
        // that follow a row to its new group.
        without.by_tier = with.by_tier;
        without.gmail_due = with.gmail_due;
        without.pending_due = with.pending_due;
        without.next_due = with.next_due;
        assert_eq!(with, without, "{id}: counts");
    }
    assert!(moved > 20, "the vectors must move rows: {moved}");
}

#[test]
fn senders_are_safe_to_print() {
    for (raw, expected) in [
        ("Ada Lovelace", Some("Ada Lovelace")),
        ("  Ada\t \nBcc: x", Some("Ada")),
        ("\u{1b}[31mAda\u{7}", Some("[31mAda")),
        ("\u{202e}Ada\u{2069}\u{200f}", Some("Ada")),
        ("Ada [fresh:: 2026-01-01]", Some("Ada [fresh: 2026-01-01]")),
        ("", None),
        (" \u{0} ", None),
    ] {
        assert_eq!(sender(raw).as_deref(), expected, "{raw:?}");
    }
}

#[test]
fn ages_round_like_the_reply_badge() {
    let now = turn_instant("2026-12-22T12:00:00Z").expect("instant");
    for (seconds, label) in [
        (-60, "now"),
        (29, "now"),
        (30, "1m"),
        (59 * 60 + 29, "59m"),
        (59 * 60 + 30, "1h"),
        (89 * 60, "1h"),
        (90 * 60, "2h"),
        (23 * 3600 + 29 * 60, "23h"),
        (23 * 3600 + 30 * 60, "1d"),
        (35 * 3600, "1d"),
        (36 * 3600, "2d"),
    ] {
        let then = now - Duration::seconds(seconds);
        assert_eq!(age_label(then, now), label, "{seconds}s");
    }
}

#[test]
fn turns_read_as_instants() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("bob.yml");
    fs::write(&config, "timezone: America/New_York\n").expect("config");
    let _env =
        TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
    for (raw, expected) in [
        ("2026-12-22T09:00:00-05:00", Some("2026-12-22T14:00:00Z")),
        ("2026-12-22T09:00:00.250Z", Some("2026-12-22T09:00:00.250Z")),
        ("2026-12-22T09:00:00", Some("2026-12-22T14:00:00Z")),
        (" 2026-12-22 09:00 ", Some("2026-12-22T14:00:00Z")),
        ("2026-12-22", Some("2026-12-22T00:00:00Z")),
        ("soon", None),
        ("", None),
    ] {
        let expected = expected.map(|text| {
            DateTime::parse_from_rfc3339(text)
                .expect("expected instant")
                .with_timezone(&Utc)
        });
        assert_eq!(turn_instant(raw), expected, "{raw:?}");
    }
}
