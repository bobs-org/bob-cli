//! Shared test vaults for the review group vectors. Each vector becomes a
//! real vault, so the scan, the link rules, the evaluator, and the queue all
//! run. The README beside each fixture describes its fields.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{
    scan::{review_rows, scan, Snapshot},
    state::{counts, queue, Counts, FreshnessRow, QueueEntry},
};
use crate::native::{config, env::TestEnvGuard, walks::agents::AgentNotes};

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
pub(super) struct Case {
    _dir: tempfile::TempDir,
    _env: TestEnvGuard,
    pub(super) snapshot: Snapshot,
}

/// `tests/fixtures/<name>/vectors.json`.
pub(super) fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/{name}/vectors.json"));
    let text = fs::read_to_string(path).expect("read fixture");
    serde_json::from_str(&text).expect("parse fixture")
}

pub(super) fn text(value: &Value) -> &str {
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
    pub(super) fn new(defaults: &Value, vector: &Value) -> Self {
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
        let mut snoozed = String::new();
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
            let link = || {
                let (_, id) = text(&row["text"]).rsplit_once('^').expect("id");
                format!("[[{}#^{id}]]", path.trim_end_matches(".md"))
            };
            if row["today"] == true {
                planned.push_str(&format!("    - {}\n", link()));
            }
            if row["snoozed"] == true {
                snoozed.push_str(&format!("- **1530** {}\n", link()));
            }
        }
        for (path, lines) in files {
            write(vault.join(path), &(lines.join("\n") + "\n"));
        }
        let today = text(&defaults["today"]).replace('-', "");
        let day = vault.join(format!("{}/{today}.md", &today[..4]));
        let mut ledger =
            format!("## Pomodoros\n\n- [ ] (0900-0930) — WORK\n{planned}");
        if !snoozed.is_empty() {
            ledger.push_str(&format!("\n## Snoozed\n\n{snoozed}"));
        }
        write(day.clone(), &ledger);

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

    /// The review input, with the `agents:` block read as the CLI reads it.
    pub(super) fn rows(&self) -> Vec<FreshnessRow> {
        let mut agents = config::load_agents_config(&config::config_path())
            .map(|agents| {
                AgentNotes::new(&self.snapshot.bob_dir, &agents.folder)
            });
        review_rows(&self.snapshot, agents.as_mut().ok()).rows
    }

    pub(super) fn queue(&self, rows: &[FreshnessRow]) -> Vec<QueueEntry> {
        queue(rows, self.snapshot.today, &self.snapshot.config)
    }

    pub(super) fn counts(&self, rows: &[FreshnessRow]) -> Counts {
        counts(rows, self.snapshot.today, &self.snapshot.config)
    }
}

pub(super) fn key(entry: &QueueEntry) -> String {
    format!("{}:{}", entry.path, entry.line)
}
