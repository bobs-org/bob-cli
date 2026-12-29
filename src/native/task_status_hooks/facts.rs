//! Per-file reconcile facts for the shared vault cache.
//!
//! Reconcile captures every note's exact bytes up front for its guarded
//! read-set preflight, then parses those bytes several times (task lines
//! for every note, pomodoro themes for daily history, area hues for the
//! theme catalog). This adapter caches only that file-local grammar work
//! against the digest of the exact captured bytes, path, settings bytes,
//! and build identity. Dependency assembly, project propagation, clock and
//! date judgments, journal folding, edits, and reports stay live. Archive
//! notes loaded on demand after the initial scan keep their direct parse
//! path; they are few targeted reads, not the vault-wide scan.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::{
    model::{TaskLine, TaskStatusType},
    parse::parse_tasks,
    snapshot_inputs,
};
use crate::native::{
    pomodoro_homes::Hue,
    pomodoro_themes::scan::{self, root_area_hue, FileTheme},
    vault_cache::{self, CacheError},
};

pub(super) const RECONCILE_NAMESPACE: &str = "reconcile-facts";
const RECONCILE_SCHEMA: u32 = 1;
const RECONCILE_INPUT_PREFIX: &[u8] = b"reconcile-facts-v2";

/// File-local reconcile inputs: task lines plus the theme catalog inputs
/// derived from the same bytes. Home `NoteFacts` stay live: production
/// home lookups parse already-captured in-memory buffers and only touch
/// disk for notes outside the task scan, so they are demand-driven rather
/// than a vault-wide grammar pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ReconcileFileFact {
    pub(super) tasks: Vec<CachedTaskLine>,
    pub(super) themes: Vec<FileTheme>,
    pub(super) area_hue: Option<Option<Hue>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CachedTaskLine {
    pub(super) line_index: usize,
    pub(super) status: char,
    pub(super) status_byte_offset: usize,
    pub(super) block_id: Option<String>,
    pub(super) task_id: Option<String>,
    pub(super) depends_on: Vec<String>,
    pub(super) scheduled: Option<NaiveDate>,
    pub(super) status_type: CachedStatusType,
    pub(super) status_recognized: bool,
    pub(super) description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum CachedStatusType {
    Todo,
    Done,
    InProgress,
    OnHold,
    Cancelled,
    NonTask,
    Empty,
}

impl CachedStatusType {
    fn from_live(value: TaskStatusType) -> Self {
        match value {
            TaskStatusType::Todo => Self::Todo,
            TaskStatusType::Done => Self::Done,
            TaskStatusType::InProgress => Self::InProgress,
            TaskStatusType::OnHold => Self::OnHold,
            TaskStatusType::Cancelled => Self::Cancelled,
            TaskStatusType::NonTask => Self::NonTask,
            TaskStatusType::Empty => Self::Empty,
        }
    }

    fn into_live(self) -> TaskStatusType {
        match self {
            Self::Todo => TaskStatusType::Todo,
            Self::Done => TaskStatusType::Done,
            Self::InProgress => TaskStatusType::InProgress,
            Self::OnHold => TaskStatusType::OnHold,
            Self::Cancelled => TaskStatusType::Cancelled,
            Self::NonTask => TaskStatusType::NonTask,
            Self::Empty => TaskStatusType::Empty,
        }
    }
}

impl CachedTaskLine {
    fn from_live(task: &TaskLine) -> Self {
        Self {
            line_index: task.line_index,
            status: task.status,
            status_byte_offset: task.status_byte_offset,
            block_id: task.block_id.clone(),
            task_id: task.task_id.clone(),
            depends_on: task.depends_on.clone(),
            scheduled: task.scheduled,
            status_type: CachedStatusType::from_live(task.status_type),
            status_recognized: task.status_recognized,
            description: task.description.clone(),
        }
    }

    fn into_live(self) -> TaskLine {
        TaskLine {
            line_index: self.line_index,
            status: self.status,
            status_byte_offset: self.status_byte_offset,
            block_id: self.block_id,
            task_id: self.task_id,
            depends_on: self.depends_on,
            scheduled: self.scheduled,
            status_type: self.status_type.into_live(),
            status_recognized: self.status_recognized,
            description: self.description,
        }
    }
}

fn parse_fact(
    path: &Path,
    relative: &str,
    bytes: &[u8],
    settings: &super::model::TasksSettings,
) -> Result<ReconcileFileFact, CacheError> {
    let contents = std::str::from_utf8(bytes).map_err(|error| {
        CacheError::new(path, io::Error::new(io::ErrorKind::InvalidData, error))
    })?;
    let tasks = parse_tasks(contents, settings)
        .iter()
        .map(CachedTaskLine::from_live)
        .collect();
    let themes = scan::scan_contents(contents);
    let relative_path = Path::new(relative);
    let area_hue = if relative_path.components().count() == 1 {
        let stem = relative_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("");
        root_area_hue(stem, contents)
    } else {
        None
    };
    Ok(ReconcileFileFact {
        tasks,
        themes,
        area_hue,
    })
}

fn settings_fingerprint(settings_bytes: Option<&[u8]>) -> Vec<u8> {
    let vault_root_stem = crate::native::vault_root::stem().as_bytes();
    let mut fingerprint = Vec::with_capacity(
        RECONCILE_INPUT_PREFIX.len()
            + 1
            + vault_root_stem.len()
            + 1
            + settings_bytes.map_or(0, <[u8]>::len),
    );
    fingerprint.extend_from_slice(RECONCILE_INPUT_PREFIX);
    fingerprint.push(0);
    fingerprint.extend_from_slice(vault_root_stem);
    fingerprint.push(0);
    match settings_bytes {
        Some(bytes) => fingerprint.extend_from_slice(bytes),
        None => fingerprint.extend_from_slice(b"missing-settings"),
    }
    fingerprint
}

/// Load cached file-local facts for already-captured note bytes.
///
/// `captured` holds the absolute path, vault-relative slash path, and the
/// exact bytes the reconcile read-set will validate. Contents are never
/// re-read from disk; persistence is gated by a current stat with the
/// shared lock-admission rules.
pub(super) fn load_reconcile_facts(
    vault: &Path,
    captured: &[(PathBuf, String, Vec<u8>)],
    settings: &super::model::TasksSettings,
    settings_bytes: Option<&[u8]>,
) -> Result<BTreeMap<String, ReconcileFileFact>, CacheError> {
    let fingerprint = settings_fingerprint(settings_bytes);
    let raw = vault_cache::load_namespace_captured(
        vault,
        captured,
        RECONCILE_NAMESPACE,
        RECONCILE_SCHEMA,
        &fingerprint,
        |path, relative, bytes| {
            Ok(vec![parse_fact(path, relative, bytes, settings)?])
        },
    )?;
    let mut facts = BTreeMap::new();
    for (relative, mut values) in raw {
        if values.len() == 1
            && let Some(fact) = values.pop()
        {
            facts.insert(relative, fact);
        } else {
            // A structurally valid envelope can still hold a
            // consumer-invalid fact vector. Fall back to a direct parse
            // of the already-captured bytes, mirroring the stats
            // adapter's invalid-vector recovery.
            let entry = captured.iter().find(|(_, key, _)| key == &relative);
            if let Some((path, _, bytes)) = entry {
                let path_buf = PathBuf::from(path);
                facts.insert(
                    relative.clone(),
                    parse_fact(&path_buf, &relative, bytes, settings)?,
                );
            }
        }
    }
    Ok(facts)
}

/// Hydrate cached task lines back into live scan tasks.
pub(super) fn hydrate_tasks(fact: &ReconcileFileFact) -> Vec<TaskLine> {
    fact.tasks
        .clone()
        .into_iter()
        .map(CachedTaskLine::into_live)
        .collect()
}

/// Theme catalog over cached file-local facts with live fallback.
///
/// Past daily history and root-area hues come from the fact map when
/// present; anything missing (including the unit-test path that passes no
/// facts) falls back to scanning the in-memory buffers, so behavior never
/// depends on cache residency. Today's ledger is always scanned live from
/// `daily_contents`: it is a single file that planning rewrites in memory.
pub(super) fn catalog_from_cached_facts(
    today: NaiveDate,
    sources: &crate::native::config::themes::ThemeSources,
    prefs: crate::native::pomodoro_themes::journal::Prefs,
    journal_warnings: Vec<String>,
    files: &[super::FileScan],
    daily_contents: &str,
    facts: &BTreeMap<String, ReconcileFileFact>,
) -> crate::native::pomodoro_themes::Catalog {
    use crate::native::pomodoro_themes::scan as theme_scan;

    // Past history: every captured daily note with a canonical date
    // before today. Cached themes win; anything missing falls back to the
    // in-memory buffers, mirroring `catalog_from_snapshots`.
    let mut dated: Vec<(NaiveDate, Vec<FileTheme>)> = Vec::new();
    for file in files {
        let Some(date) = super::sync::canonical_daily_date(&file.relative_path)
        else {
            continue;
        };
        if date >= today {
            continue;
        }
        let relative_slash =
            file.relative_path.to_string_lossy().replace('\\', "/");
        let themes = facts
            .get(&relative_slash)
            .map(|fact| fact.themes.clone())
            .unwrap_or_else(|| theme_scan::scan_contents(&file.contents));
        if !themes.is_empty() {
            dated.push((date, themes));
        }
    }
    dated.sort_by_key(|(date, _)| *date);
    let mut records = std::collections::BTreeMap::new();
    let mut days: std::collections::BTreeMap<
        NaiveDate,
        std::collections::BTreeSet<String>,
    > = std::collections::BTreeMap::new();
    for (date, themes) in dated {
        snapshot_inputs::merge_snapshot_file_for_reconcile(
            &mut records,
            &mut days,
            date,
            &themes,
        );
    }
    // Today: the captured daily ledger, scanned live. It is one file that
    // planning rewrites in memory, so caching it buys nothing.
    let today_themes = theme_scan::scan_contents(daily_contents);
    snapshot_inputs::merge_snapshot_file_for_reconcile(
        &mut records,
        &mut days,
        today,
        &today_themes,
    );
    for theme in &today_themes {
        if let Some(record) = records.get_mut(&theme.key) {
            record.today = Some(if theme.open {
                crate::native::pomodoro_themes::TodayPresence::Open
            } else {
                crate::native::pomodoro_themes::TodayPresence::Closed
            });
        }
    }
    // Root areas: top-level captured notes with area frontmatter. Cached
    // hues win; the fallback matches `catalog_from_snapshots` exactly.
    let mut areas = std::collections::BTreeMap::new();
    for file in files {
        if file.relative_path.components().count() != 1 {
            continue;
        }
        let relative_slash =
            file.relative_path.to_string_lossy().replace('\\', "/");
        let cached = facts.get(&relative_slash).and_then(|fact| fact.area_hue);
        let hue = if facts.contains_key(&relative_slash) {
            cached
        } else {
            let Some(name) = file
                .relative_path
                .file_name()
                .and_then(|name| name.to_str())
            else {
                continue;
            };
            if !name.ends_with(".md") {
                continue;
            }
            let stem = name.trim_end_matches(".md");
            theme_scan::root_area_hue(stem, &file.contents)
        };
        if let Some(hue) = hue {
            let Some(name) = file
                .relative_path
                .file_name()
                .and_then(|name| name.to_str())
            else {
                continue;
            };
            let stem = name.trim_end_matches(".md");
            let key = crate::native::plan_budget::normalize_component(stem);
            areas.insert(key, hue);
        }
    }
    let mut warnings = journal_warnings;
    if let Some(warning) = sources.warning.clone() {
        warnings.push(warning);
    }
    crate::native::pomodoro_themes::Catalog::from_snapshot_parts(
        today,
        records,
        days,
        prefs,
        areas,
        sources.clone(),
        warnings,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn flipping_only_vault_root_recomputes_reconcile_area_hue() {
        let vault = tempfile::tempdir().expect("vault");
        let cache = tempfile::tempdir().expect("cache");
        let _env = crate::native::env::TestEnvGuard::set(&[(
            "XDG_CACHE_HOME",
            Some(cache.path().as_os_str()),
        )]);
        let dev_path = vault.path().join("dev.md");
        let dev_text =
            "---\ntype: [[area]]\nparent: \"[[life]]\"\ncolor: blue\n---\n";
        fs::write(&dev_path, dev_text).unwrap();
        let cash_path = vault.path().join("cash.md");
        let cash_text =
            "---\ntype: [[area]]\nparent: \"[[root]]\"\ncolor: magenta\n---\n";
        fs::write(&cash_path, cash_text).unwrap();

        let captured = vec![
            (dev_path, "dev.md".to_owned(), dev_text.as_bytes().to_vec()),
            (
                cash_path,
                "cash.md".to_owned(),
                cash_text.as_bytes().to_vec(),
            ),
        ];
        let settings =
            super::super::settings::read_tasks_settings(vault.path());

        let under_root =
            load_reconcile_facts(vault.path(), &captured, &settings, None)
                .expect("root facts");
        assert_eq!(under_root["dev.md"].area_hue, None);
        assert_eq!(under_root["cash.md"].area_hue, Some(Some(Hue::Magenta)));

        {
            let _life =
                crate::native::vault_root::TestVaultRootGuard::set("life");
            let under_life =
                load_reconcile_facts(vault.path(), &captured, &settings, None)
                    .expect("life facts");
            assert_eq!(under_life["dev.md"].area_hue, Some(Some(Hue::Blue)));
            assert_eq!(under_life["cash.md"].area_hue, None);
        }

        let back_to_root =
            load_reconcile_facts(vault.path(), &captured, &settings, None)
                .expect("root facts again");
        assert_eq!(back_to_root["dev.md"].area_hue, None);
        assert_eq!(back_to_root["cash.md"].area_hue, Some(Some(Hue::Magenta)));
    }
}
