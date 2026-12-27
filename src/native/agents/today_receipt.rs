//! Which agent tasks today's note has had, so Bob links each at most once a
//! day and a link somebody removed stays removed.
//!
//! Contract: `docs/agents.md` § Today links. One file on this host,
//! `$XDG_STATE_HOME/bob-cli/agents/today.json`, for one day, with a list for
//! each vault. It only ever keeps Bob from adding a link: a file that is
//! missing, damaged, or from another day counts as empty.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::native::{env as bob_env, snooze::state::TaskIdentity};

use super::store::atomic_write;

const SCHEMA_VERSION: u32 = 1;

/// Who saw a task in today's note, or put it there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Recorder {
    /// `bob agents today -w`, over the day's pickups.
    Pickup,
    /// `bob agents today -w -t TASK`.
    Task,
    /// `bob capture`, for a task it newly tagged.
    Capture,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    route: PathBuf,
    block_id: String,
    recorded_by: Recorder,
    recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Receipt {
    schema_version: u32,
    /// `YYYY-MM-DD` in Bob's day zone.
    date: String,
    /// Canonical vault root to the tasks its note has had.
    vaults: BTreeMap<String, Vec<Entry>>,
}

pub(crate) fn path() -> PathBuf {
    bob_env::bob_cli_state_dir().join("agents/today.json")
}

fn load(today: NaiveDate) -> Receipt {
    fs::read_to_string(path())
        .ok()
        .and_then(|text| serde_json::from_str::<Receipt>(&text).ok())
        .filter(|receipt| {
            receipt.schema_version == SCHEMA_VERSION
                && receipt.date == today.to_string()
        })
        .unwrap_or_else(|| Receipt {
            schema_version: SCHEMA_VERSION,
            date: today.to_string(),
            vaults: BTreeMap::new(),
        })
}

fn vault_key(vault: &Path) -> String {
    fs::canonicalize(vault)
        .unwrap_or_else(|_| vault.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// The tasks that this vault's note has had today.
pub(crate) fn had(vault: &Path, today: NaiveDate) -> BTreeSet<TaskIdentity> {
    load(today)
        .vaults
        .remove(&vault_key(vault))
        .unwrap_or_default()
        .into_iter()
        .map(|entry| TaskIdentity {
            route: entry.route,
            block_id: entry.block_id,
        })
        .collect()
}

/// Add tasks that today's note has. Call it only after the vault write has
/// landed. The first record of a task stays; nothing new writes nothing. A
/// failure comes back as the warning to show; the vault write stands.
pub(crate) fn record<'a>(
    vault: &Path,
    today: NaiveDate,
    now: &str,
    recorder: Recorder,
    tasks: impl IntoIterator<Item = &'a TaskIdentity>,
) -> Result<(), String> {
    let mut receipt = load(today);
    let entries = receipt.vaults.entry(vault_key(vault)).or_default();
    let before = entries.len();
    for task in tasks {
        let is_known = entries.iter().any(|entry| {
            entry.route == task.route && entry.block_id == task.block_id
        });
        if !is_known {
            entries.push(Entry {
                route: task.route.clone(),
                block_id: task.block_id.clone(),
                recorded_by: recorder,
                recorded_at: now.to_owned(),
            });
        }
    }
    if entries.len() == before {
        return Ok(());
    }
    let mut text =
        serde_json::to_string_pretty(&receipt).expect("the receipt serializes");
    text.push('\n');
    atomic_write(&path(), &text).map_err(|error| {
        format!(
            "could not write {}: {error}; a link you remove today may come back",
            path().display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::env::TestEnvGuard;

    fn state() -> (tempfile::TempDir, TestEnvGuard) {
        let temp = tempfile::tempdir().expect("tempdir");
        let guard = TestEnvGuard::set(&[(
            "XDG_STATE_HOME",
            Some(temp.path().as_os_str()),
        )]);
        (temp, guard)
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("date")
    }

    fn task(route: &str, block_id: &str) -> TaskIdentity {
        TaskIdentity {
            route: PathBuf::from(route),
            block_id: block_id.to_owned(),
        }
    }

    #[test]
    fn keeps_the_first_record_and_starts_each_day_empty() {
        let (temp, _env) = state();
        let today = day("2026-12-14");
        let plants = task("garden.md", "plants");
        let record = |now, recorder, tasks: &[TaskIdentity]| {
            super::record(temp.path(), today, now, recorder, tasks)
                .expect("record");
        };
        record("first", Recorder::Task, std::slice::from_ref(&plants));
        let written = fs::read_to_string(path()).expect("receipt");
        assert!(written.contains(r#""recorded_by": "task""#), "{written}");
        record("second", Recorder::Pickup, std::slice::from_ref(&plants));
        assert_eq!(fs::read_to_string(path()).expect("receipt"), written);

        let beds = task("garden.md", "beds");
        record("third", Recorder::Pickup, std::slice::from_ref(&beds));
        assert_eq!(had(temp.path(), today), BTreeSet::from([plants, beds]));
        assert!(had(temp.path(), day("2026-12-15")).is_empty());
    }

    #[test]
    fn vaults_do_not_share_a_record() {
        let (temp, _env) = state();
        let today = day("2026-12-14");
        let (first, second) = (temp.path().join("a"), temp.path().join("b"));
        let plants = task("garden.md", "plants");
        for vault in [&first, &second] {
            assert!(had(vault, today).is_empty());
            record(vault, today, "now", Recorder::Pickup, [&plants])
                .expect("record");
        }
        assert!(had(&first, today).contains(&plants));
    }

    #[test]
    fn a_damaged_file_counts_as_empty() {
        let (temp, _env) = state();
        let today = day("2026-12-14");
        fs::create_dir_all(path().parent().expect("parent")).expect("mkdir");
        for damage in ["", "{", r#"{"schema_version":9}"#] {
            fs::write(path(), damage).expect("damage");
            assert!(had(temp.path(), today).is_empty(), "{damage}");
        }
        let plants = task("garden.md", "plants");
        record(temp.path(), today, "now", Recorder::Pickup, [&plants])
            .expect("record over the damage");
        assert!(had(temp.path(), today).contains(&plants));
    }
}
