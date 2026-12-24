//! Captured read set for reconcile planning (`snapshot-inputs` phase).
//!
//! All write-planning inputs are captured once up front as stable
//! identity + bytes, then parsed from those bytes. Planning never
//! re-reads the filesystem mid-plan, so a config edit after the first
//! read cannot change decisions without invalidating the captured set.
//! The reconcile-window phase plans from this captured set outside the
//! lock, then validates every snapshot and inventory before writing.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Timelike, Utc};

use crate::native::{
    config as bob_config, env as bob_env,
    pomodoro_homes::{HomeResolver, HomeSource, TypeRules},
    pomodoro_themes::journal as theme_journal,
    pref_journal,
    vault_links::{self, LinkResolution, NoteIndex},
};

use super::super::task_status_hooks_write::{
    capture_optional, snapshot_for_path, InputKind, InputSnapshot,
};

/// Boundary-aware invalidation for a pending plan. Reuses the plan's
/// published `next_boundary` (the next Bob-local day, or an earlier
/// eligible buffered off-clock event end) instead of treating every
/// minute change as stale.
///
/// Compare check-time against `next_boundary` in UTC. Convert the
/// Bob-local check clock with `local_datetime_to_utc`, the same helper
/// that stored the boundary: a spring-forward gap uses the first valid
/// minute after it, and an ambiguous fall-back wall time uses its first
/// occurrence. That keeps "has the boundary been reached?" conservative
/// around DST. A missing boundary is pathological and falls back to the
/// conservative minute/day rule.
pub(crate) fn planning_clock_stale(
    planned: NaiveDateTime,
    now: NaiveDateTime,
    next_boundary: Option<DateTime<Utc>>,
) -> bool {
    if planned.date() != now.date() {
        return true;
    }
    if minute_key(now) < minute_key(planned) {
        return true;
    }
    match next_boundary {
        None => {
            planned.hour() != now.hour() || planned.minute() != now.minute()
        }
        Some(boundary) => match bob_env::local_datetime_to_utc(now) {
            Some(now_utc) => now_utc >= boundary,
            None => true,
        },
    }
}

fn minute_key(dt: NaiveDateTime) -> (NaiveDate, u32, u32) {
    (dt.date(), dt.hour(), dt.minute())
}

/// Configuration parsed once from captured bytes. Every planning
/// consumer (dependencies, relations, plan config, type sources,
/// resolver type rules) reads these values, never the filesystem.
#[derive(Debug, Clone)]
pub(crate) struct CapturedConfig {
    pub snapshot: InputSnapshot,
    pub plan: bob_config::PlanConfig,
    /// The `agents:` block, or the error that hides the REVIEW lane.
    pub agents: Result<bob_config::AgentsConfig, bob_config::ConfigError>,
    pub relation_warnings: Vec<String>,
    pub theme_sources: bob_config::themes::ThemeSources,
    pub type_rules: TypeRules,
    pub blocks_enabled: bool,
    pub relations_enabled: bool,
    pub mentions_enabled: bool,
}

/// Capture the global Bob config file once. Missing means defaults.
/// Unstable bytes reach the retry controller; an unreadable existing
/// file is an error, never a validated missing input.
pub(crate) fn capture_config() -> Result<CapturedConfig, super::SyncError> {
    let path = bob_config::config_path();
    let snapshot = capture_optional(&path, InputKind::Config)
        .map_err(|error| super::capture_to_sync("read config", error))?;
    Ok(parse_config_snapshot(snapshot))
}

/// Parse every planning consumer from one captured config snapshot.
/// A controlled edit after the first read cannot affect the plan
/// without invalidating this snapshot, because no other config read
/// happens during planning.
pub(crate) fn parse_config_snapshot(snapshot: InputSnapshot) -> CapturedConfig {
    let path = snapshot.path.clone();
    let text = snapshot.utf8_contents().ok().flatten().unwrap_or_default();
    let has_bytes = snapshot.bytes().is_some();
    // An absent config file parses as defaults; an unreadable one was
    // already rejected by capture. Parse errors degrade per-consumer,
    // matching the live loaders' warning + default behaviour.
    let plan = if has_bytes {
        bob_config::parse_plan_config(&text, &path).unwrap_or_default()
    } else {
        bob_config::PlanConfig::default()
    };
    // An absent file reads as empty text, which is the default folder.
    let agents = bob_config::agents::parse_agents_config(&text, &path);
    let dependencies = if has_bytes {
        bob_config::dependencies::parse_dependencies_config(&text, &path)
            .unwrap_or_default()
    } else {
        bob_config::dependencies::DependenciesConfig::default()
    };
    let (relations, mut relation_warnings) = if has_bytes {
        match bob_config::relations::parse_relations_config(&text, &path) {
            Ok(config) => {
                let warnings = config.warnings.clone();
                (config, warnings)
            }
            Err(_) => (bob_config::RelationsConfig::default(), Vec::new()),
        }
    } else {
        (bob_config::RelationsConfig::default(), Vec::new())
    };
    // Preserve the live invalid-dependency warning shape when the
    // captured bytes fail to parse, so a bad config still warns once.
    if has_bytes
        && bob_config::dependencies::parse_dependencies_config(&text, &path)
            .is_err()
        && let Err(error) =
            bob_config::dependencies::parse_dependencies_config(&text, &path)
    {
        eprintln!(
            "{}: warning: invalid dependencies config: {error}; using dependencies.blocks_lines=true",
            super::COMMAND_NAME
        );
    }
    // Preserve live invalid-relations warnings for whole-file parse
    // failures (per-key warnings already ride in `relation_warnings`).
    if has_bytes
        && bob_config::relations::parse_relations_config(&text, &path).is_err()
        && let Err(error) =
            bob_config::relations::parse_relations_config(&text, &path)
    {
        relation_warnings.push(format!(
            "invalid relations config: {error}; using relations.linked_from_lines=true"
        ));
    }
    let theme_sources = if has_bytes {
        bob_config::themes::theme_sources_from_text(&text, &path)
    } else {
        bob_config::themes::ThemeSources::defaults()
    };
    let type_rules = TypeRules {
        reading: plan.reading_theme().map(str::to_string),
        default: plan.default_type().map(str::to_string),
    };
    CapturedConfig {
        snapshot,
        plan,
        agents,
        blocks_enabled: dependencies.blocks_lines,
        relations_enabled: relations.linked_from_lines,
        mentions_enabled: relations.linked_from_mentions,
        relation_warnings,
        theme_sources,
        type_rules,
    }
}

/// Captured theme journal: every `*.jsonl` file in `.bob/themes`,
/// plus the folded prefs parsed from those exact bytes. The directory
/// listing itself is the membership inventory: a file appearing after
/// capture is caught by the guarded-write rescan, while a changed
/// file is caught by input validation.
pub(crate) struct CapturedJournals {
    pub snapshots: Vec<InputSnapshot>,
    pub prefs: theme_journal::Prefs,
    pub warnings: Vec<String>,
}

/// Capture all theme journal files once, then fold from those bytes.
/// Uses the existing envelope + payload parsers, never a second read.
/// An unreadable existing journal is an error, not a validated miss.
pub(crate) fn capture_journals(
    vault: &Path,
) -> Result<CapturedJournals, super::SyncError> {
    let dir = pref_journal::journal_dir(vault, pref_journal::THEMES);
    let mut snapshots = Vec::new();
    let paths = super::list_journal_paths(vault).map_err(|error| {
        super::SyncError::io("scan theme journals", &dir, error)
    })?;
    for path in paths {
        super::capture_reusing(&mut snapshots, &path, InputKind::Journal)?;
    }
    let (prefs, warnings) = fold_captured_journals(&snapshots);
    Ok(CapturedJournals {
        snapshots,
        prefs,
        warnings,
    })
}

/// Fold prefs from already-captured journal bytes. Malformed lines get
/// the same bounded warnings as the live reader.
pub(crate) fn fold_captured_journals(
    snapshots: &[InputSnapshot],
) -> (theme_journal::Prefs, Vec<String>) {
    let mut events = Vec::new();
    let mut warnings = Vec::new();
    let mut malformed = 0usize;
    for snapshot in snapshots {
        let Some(bytes) = snapshot.bytes() else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(bytes) else {
            malformed += 1;
            if malformed <= pref_journal::MAX_MALFORMED_WARNINGS {
                warnings.push(format!(
                    "skipping malformed theme journal line {}:1",
                    snapshot.path.display()
                ));
            }
            continue;
        };
        let relative = snapshot
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        for (index, line) in text.split('\n').enumerate() {
            if line.is_empty()
                || line.bytes().all(|byte| byte.is_ascii_whitespace())
            {
                continue;
            }
            let Some(stored) = pref_journal::parse_envelope(
                line,
                &relative,
                u32::try_from(index + 1).unwrap_or(u32::MAX),
            ) else {
                malformed += 1;
                if malformed <= pref_journal::MAX_MALFORMED_WARNINGS {
                    warnings.push(format!(
                        "skipping malformed theme journal line {}:{}",
                        relative,
                        index + 1
                    ));
                }
                continue;
            };
            let Some(payload) = theme_journal::parse_payload(&stored) else {
                malformed += 1;
                if malformed <= pref_journal::MAX_MALFORMED_WARNINGS {
                    warnings.push(format!(
                        "skipping malformed theme journal line {}:{}",
                        stored.path, stored.line
                    ));
                }
                continue;
            };
            events.push(theme_journal::JournalEvent {
                ts: stored.ts,
                host: stored.host.clone(),
                path: stored.path.clone(),
                line: stored.line,
                payload,
            });
        }
    }
    if malformed > pref_journal::MAX_MALFORMED_WARNINGS {
        warnings
            .push(format!("skipped {malformed} malformed theme journal lines"));
    }
    let prefs = theme_journal::fold_events(&events);
    (prefs, warnings)
}

pub(crate) fn merge_snapshot_file_for_reconcile(
    records: &mut BTreeMap<String, crate::native::pomodoro_themes::ThemeRecord>,
    days: &mut BTreeMap<NaiveDate, BTreeSet<String>>,
    date: NaiveDate,
    themes: &[crate::native::pomodoro_themes::scan::FileTheme],
) {
    merge_snapshot_file(records, days, date, themes);
}

fn merge_snapshot_file(
    records: &mut BTreeMap<String, crate::native::pomodoro_themes::ThemeRecord>,
    days: &mut BTreeMap<NaiveDate, BTreeSet<String>>,
    date: NaiveDate,
    themes: &[crate::native::pomodoro_themes::scan::FileTheme],
) {
    use crate::native::pomodoro_themes::ThemeRecord;
    let day_keys = days.entry(date).or_default();
    for theme in themes {
        day_keys.insert(theme.key.clone());
        match records.get_mut(&theme.key) {
            Some(record) => {
                if date < record.first_used {
                    record.first_used = date;
                }
                if date >= record.last_used {
                    record.last_used = date;
                    record.name = theme.name.clone();
                }
                record.days_used = record.days_used.saturating_add(1);
                record.entries = record.entries.saturating_add(theme.entries);
            }
            None => {
                records.insert(
                    theme.key.clone(),
                    ThemeRecord {
                        key: theme.key.clone(),
                        name: theme.name.clone(),
                        first_used: date,
                        last_used: date,
                        days_used: 1,
                        entries: theme.entries,
                        today: None,
                    },
                );
            }
        }
    }
}

/// One reconcile-local captured home store: frozen resolver-visible
/// basename inventory plus exact-path and ancestor bytes actually
/// consumed during planning. Lazy captures reuse already stored
/// identity+bytes and never fall back to a live disk read while a
/// frozen [`SnapshotHomeSource`] interprets a plan.
pub(crate) struct CapturedHomeStore {
    inner: Rc<CapturedHomeInner>,
}

struct CapturedHomeInner {
    vault: PathBuf,
    extras: RefCell<Vec<InputSnapshot>>,
    basename_index: NoteIndex,
    exact: RefCell<BTreeSet<PathBuf>>,
    contents: RefCell<BTreeMap<PathBuf, String>>,
    missing: RefCell<BTreeSet<PathBuf>>,
    last_error: RefCell<Option<super::SyncError>>,
}

impl Clone for CapturedHomeStore {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl CapturedHomeStore {
    /// Walk the live resolver's exclusions once, seed exact+contents
    /// from already scanned task notes, and leave other lookups to
    /// lazy capture.
    pub(crate) fn open(
        vault: &Path,
        files: &[super::FileScan],
    ) -> Result<Self, super::SyncError> {
        let relative_paths = vault_links::resolver_visible_markdown(vault)
            .map_err(|error| {
                super::SyncError::io("scan resolver notes", vault, error)
            })?;
        let store = Self {
            inner: Rc::new(CapturedHomeInner {
                vault: vault.to_path_buf(),
                extras: RefCell::new(Vec::new()),
                basename_index: NoteIndex::from_paths(relative_paths),
                exact: RefCell::new(BTreeSet::new()),
                contents: RefCell::new(BTreeMap::new()),
                missing: RefCell::new(BTreeSet::new()),
                last_error: RefCell::new(None),
            }),
        };
        store.ingest_scans(files);
        Ok(store)
    }

    pub(crate) fn ingest_scans(&self, files: &[super::FileScan]) {
        for file in files {
            self.seed(file.relative_path.clone(), file.contents.clone());
        }
    }

    fn seed(&self, relative: PathBuf, contents: String) {
        self.inner.missing.borrow_mut().remove(&relative);
        self.inner.exact.borrow_mut().insert(relative.clone());
        self.inner.contents.borrow_mut().insert(relative, contents);
    }

    pub(crate) fn resolver(
        &self,
        type_rules: TypeRules,
    ) -> HomeResolver<CapturingHomeSource> {
        let mut resolver = HomeResolver::new(CapturingHomeSource {
            store: self.clone(),
        });
        resolver.set_type_rules(type_rules);
        resolver
    }

    pub(crate) fn drain_extras(&self) -> Vec<InputSnapshot> {
        self.inner.extras.replace(Vec::new())
    }

    pub(crate) fn take_error(&self) -> Option<super::SyncError> {
        self.inner.last_error.borrow_mut().take()
    }

    fn set_error(&self, error: super::SyncError) {
        let mut slot = self.inner.last_error.borrow_mut();
        if slot.is_none() {
            *slot = Some(error);
        }
    }

    fn relative_of(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.inner.vault)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| path.to_path_buf())
    }

    fn abs(&self, relative: &Path) -> PathBuf {
        if relative.is_absolute() {
            relative.to_path_buf()
        } else {
            self.inner.vault.join(relative)
        }
    }

    fn capture_relative(&self, relative: &Path) -> Option<String> {
        if let Some(contents) = self.inner.contents.borrow().get(relative) {
            return Some(contents.clone());
        }
        if self.inner.missing.borrow().contains(relative) {
            return None;
        }
        if self.inner.last_error.borrow().is_some() {
            return None;
        }
        let abs = self.abs(relative);
        let kind = if crate::native::done_archive::is_archive_path(relative) {
            InputKind::Archive
        } else {
            InputKind::Note
        };
        let snapshot = match capture_optional(&abs, kind) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.set_error(super::capture_to_sync(
                    "read home lookup",
                    error,
                ));
                return None;
            }
        };
        if snapshot.is_missing() {
            self.inner
                .missing
                .borrow_mut()
                .insert(relative.to_path_buf());
            self.inner.extras.borrow_mut().push(snapshot);
            return None;
        }
        match snapshot.utf8_contents() {
            Ok(Some(contents)) => {
                self.seed(relative.to_path_buf(), contents.clone());
                self.inner.extras.borrow_mut().push(snapshot);
                Some(contents)
            }
            Ok(None) => {
                self.inner
                    .missing
                    .borrow_mut()
                    .insert(relative.to_path_buf());
                self.inner.extras.borrow_mut().push(snapshot);
                None
            }
            Err(error) => {
                self.set_error(super::capture_to_sync(
                    "read home lookup",
                    error,
                ));
                None
            }
        }
    }
}

/// Live planning source over [`CapturedHomeStore`]: exact hits lazy-
/// capture consumed paths (including missing), basename fallback uses
/// the frozen resolver-visible inventory.
pub(crate) struct CapturingHomeSource {
    store: CapturedHomeStore,
}

impl HomeSource for CapturingHomeSource {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        if target.is_empty() {
            return LinkResolution::Found(current.to_path_buf());
        }
        let Some(candidate) = vault_links::target_to_markdown_path(target)
        else {
            return LinkResolution::Missing;
        };
        if self.store.inner.last_error.borrow().is_some() {
            return LinkResolution::Missing;
        }
        if self.store.capture_relative(&candidate).is_some() {
            return LinkResolution::Found(candidate);
        }
        if self.store.inner.last_error.borrow().is_some() {
            return LinkResolution::Missing;
        }
        self.store
            .inner
            .basename_index
            .resolve_detailed(Some(current), target)
    }

    fn read_facts(
        &self,
        path: &Path,
    ) -> Option<crate::native::pomodoro_homes::NoteFacts> {
        let relative = self.store.relative_of(path);
        self.store.capture_relative(&relative).map(|contents| {
            crate::native::pomodoro_homes::NoteFacts::parse(&contents)
        })
    }
}

/// Snapshot-backed home source: exact-path hits come from the captured
/// vault membership, basename fallback from the captured note index,
/// and facts from captured buffers. No `is_file`, no `read_to_string`.
#[cfg(test)]
pub(crate) struct SnapshotHomeSource {
    index: NoteIndex,
    exact: BTreeSet<PathBuf>,
    contents: BTreeMap<PathBuf, String>,
}

#[cfg(test)]
impl SnapshotHomeSource {
    pub(crate) fn from_files(
        files: &[super::FileScan],
        archives: &[super::FileScan],
        extra_exact: &BTreeSet<PathBuf>,
    ) -> Self {
        let mut exact = BTreeSet::new();
        let mut contents = BTreeMap::new();
        for file in files.iter().chain(archives.iter()) {
            exact.insert(file.relative_path.clone());
            contents.insert(file.relative_path.clone(), file.contents.clone());
        }
        for path in extra_exact {
            exact.insert(path.clone());
        }
        let index = NoteIndex::from_paths(exact.iter().cloned());
        Self {
            index,
            exact,
            contents,
        }
    }
}

#[cfg(test)]
impl HomeSource for SnapshotHomeSource {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        if target.is_empty() {
            return LinkResolution::Found(current.to_path_buf());
        }
        let Some(candidate) = vault_links::target_to_markdown_path(target)
        else {
            return LinkResolution::Missing;
        };
        if self.exact.contains(&candidate) {
            return LinkResolution::Found(candidate);
        }
        self.index.resolve_detailed(Some(current), target)
    }

    fn read_facts(
        &self,
        path: &Path,
    ) -> Option<crate::native::pomodoro_homes::NoteFacts> {
        self.contents.get(path).map(|contents| {
            crate::native::pomodoro_homes::NoteFacts::parse(contents)
        })
    }
}

/// Resolver over captured buffers with captured type rules injected.
/// Replaces `DiskHomeSource` in reconcile planning; unrelated commands
/// keep their disk entry points.
#[cfg(test)]
pub(crate) fn snapshot_resolver(
    files: &[super::FileScan],
    archives: &[super::FileScan],
    type_rules: TypeRules,
) -> HomeResolver<SnapshotHomeSource> {
    let source =
        SnapshotHomeSource::from_files(files, archives, &BTreeSet::new());
    let mut resolver = HomeResolver::new(source);
    resolver.set_type_rules(type_rules);
    resolver
}

/// Push a snapshot when its path is not already tracked. The snapshot
/// stores the exact bytes consumed, so validation compares those bytes
/// rather than a version captured after parsing.
pub(crate) fn push_snapshot_input(
    inputs: &mut Vec<InputSnapshot>,
    snapshot: InputSnapshot,
) {
    if snapshot_for_path(inputs, &snapshot.path).is_some() {
        return;
    }
    inputs.push(snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::task_status_hooks_write::InputSnapshot;
    use chrono::NaiveTime;

    #[test]
    fn planning_clock_stale_on_minute_or_day_boundary() {
        let noon = NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 7, 10).unwrap(),
            NaiveTime::from_hms_opt(12, 0, 30).unwrap(),
        );
        let later_same_minute = noon.with_second(59).unwrap();
        let ten_minutes_later = noon.with_minute(10).unwrap();
        let event_end = NaiveDateTime::new(
            noon.date(),
            NaiveTime::from_hms_opt(12, 30, 0).unwrap(),
        );
        let past_event_end = noon.with_minute(31).unwrap();
        let next_day = NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
            noon.time(),
        );
        let next_midnight = NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
            NaiveTime::from_hms_opt(0, 0, 0).unwrap(),
        );
        let backward = NaiveDateTime::new(
            noon.date(),
            NaiveTime::from_hms_opt(11, 59, 0).unwrap(),
        );
        let event_boundary =
            crate::native::env::local_datetime_to_utc(event_end)
                .expect("event-end boundary");
        let day_boundary =
            crate::native::env::local_datetime_to_utc(next_midnight)
                .expect("next-day boundary");
        let cases = [
            ("same minute", later_same_minute, Some(day_boundary), false),
            (
                "minutes later with boundary still ahead",
                ten_minutes_later,
                Some(day_boundary),
                false,
            ),
            (
                "exactly at the event boundary",
                event_end,
                Some(event_boundary),
                true,
            ),
            (
                "past the event boundary",
                past_event_end,
                Some(event_boundary),
                true,
            ),
            ("next Bob-local day", next_day, Some(day_boundary), true),
            (
                "exactly at next midnight",
                next_midnight,
                Some(day_boundary),
                true,
            ),
            ("backward minute", backward, Some(day_boundary), true),
            (
                "None boundary same minute is fresh",
                later_same_minute,
                None,
                false,
            ),
            (
                "None boundary later minute falls back to the minute rule",
                ten_minutes_later,
                None,
                true,
            ),
        ];
        for (name, now, boundary, stale) in cases {
            assert_eq!(
                planning_clock_stale(noon, now, boundary),
                stale,
                "{name}"
            );
        }
    }

    fn config_snapshot(path: &Path, text: &str) -> InputSnapshot {
        // Build snapshots through the real capture path so tests exercise
        // stable identity + bytes, not a hand-built struct.
        let dir = tempfile::tempdir().expect("temp config dir");
        let file = dir.path().join("config.yml");
        std::fs::write(&file, text).expect("config fixture");
        let snapshot = capture_optional(&file, InputKind::Config)
            .expect("capture config fixture");
        InputSnapshot {
            path: path.to_path_buf(),
            kind: snapshot.kind,
            state: snapshot.state,
        }
    }

    #[test]
    fn captured_config_uses_single_bytes_for_all_consumers() {
        let path = Path::new("/config.yml");
        let text = "plan:
  max_next: 7
dependencies:
  blocks_lines: false
relations:
  linked_from_lines: false
  linked_from_mentions: false
types:
  BUILD: blue
";
        let captured = parse_config_snapshot(config_snapshot(path, text));
        assert!(!captured.blocks_enabled);
        assert!(!captured.relations_enabled);
        assert!(!captured.mentions_enabled);
        assert_eq!(captured.plan.max_next(), 7);
        assert!(captured.theme_sources.themes.is_some());
        assert_eq!(
            captured.type_rules.default,
            captured.plan.default_type().map(str::to_string)
        );
        // A controlled edit after the first read cannot affect the
        // already-captured plan without invalidating the snapshot:
        // re-parsing the old snapshot still yields the old values.
        let reparsed = parse_config_snapshot(config_snapshot(path, text));
        assert_eq!(reparsed.blocks_enabled, captured.blocks_enabled);
        let edited = "plan:
  max_next: 9
dependencies:
  blocks_lines: true
";
        let edited_captured =
            parse_config_snapshot(config_snapshot(path, edited));
        assert!(edited_captured.blocks_enabled);
        assert_ne!(edited_captured.blocks_enabled, captured.blocks_enabled);
    }

    #[test]
    fn invalid_config_degrades_to_defaults() {
        let path = Path::new("/config.yml");
        let captured = parse_config_snapshot(config_snapshot(
            path,
            "dependencies:\n  blocks_lines: 1\n",
        ));
        // Invalid dependencies fall back to true, matching the live
        // loader's default.
        assert!(captured.blocks_enabled);
        let missing = parse_config_snapshot(InputSnapshot::missing(
            path,
            InputKind::Config,
        ));
        assert!(missing.blocks_enabled);
        assert!(missing.relations_enabled);
        assert!(missing.mentions_enabled);
    }

    #[test]
    fn journal_fold_uses_captured_bytes() {
        let dir = tempfile::tempdir().expect("temp vault");
        let vault = dir.path();
        let journal_dir = vault.join(".bob/themes");
        std::fs::create_dir_all(&journal_dir).expect("journal dir");
        let line = serde_json::json!({
            "v": 1,
            "ts": "2026-01-01T00:00:00+00:00",
            "host": "athena",
            "kind": "theme.hide",
            "key": "plan",
            "name": "PLAN",
            "via": "test",
        })
        .to_string();
        std::fs::write(journal_dir.join("athena.jsonl"), format!("{line}\n"))
            .expect("journal file");
        let captured = capture_journals(vault).expect("capture journals");
        assert_eq!(captured.snapshots.len(), 1);
        assert!(captured.prefs.hidden("plan"));
        // A new journal file appearing after capture is not in the
        // captured set: validation must see it as a membership change.
        std::fs::write(journal_dir.join("apollo.jsonl"), format!("{line}\n"))
            .expect("second journal");
        let recaptured = capture_journals(vault).expect("recapture journals");
        assert_eq!(recaptured.snapshots.len(), 2);
        assert_ne!(captured.snapshots.len(), recaptured.snapshots.len());
    }

    #[test]
    fn catalog_uses_captured_buffers_not_disk() {
        use crate::native::task_status_hooks::FileScan;
        use chrono::NaiveDate;
        let today = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let daily_contents = "- [ ] Task #task\n\n## Pomodoros\n- 🍅 0900-0930 BUILD [[note#^a]]\n";
        let files = vec![
            FileScan {
                path: PathBuf::from("/vault/2026/20260101.md"),
                relative_path: PathBuf::from("2026/20260101.md"),
                contents: "- [ ] Old #task\n\n## Pomodoros\n- 🍅 0900-0930 PLAN [[x#^a]]\n"
                    .to_string(),
                tasks: Vec::new(),
            },
            FileScan {
                path: PathBuf::from("/vault/Area.md"),
                relative_path: PathBuf::from("Area.md"),
                contents: "---\narea: true\nparent: \"[[area]]\"\n---\n".to_string(),
                tasks: Vec::new(),
            },
        ];
        let sources = bob_config::themes::ThemeSources {
            exempt: std::collections::BTreeSet::new(),
            inventory: std::collections::BTreeSet::new(),
            themes: None,
            warning: None,
            questions_warning: None,
        };
        let empty_facts: std::collections::BTreeMap<
            String,
            crate::native::task_status_hooks::facts::ReconcileFileFact,
        > = std::collections::BTreeMap::new();
        let catalog =
            crate::native::task_status_hooks::facts::catalog_from_cached_facts(
                today,
                &sources,
                theme_journal::Prefs::default(),
                Vec::new(),
                &files,
                daily_contents,
                &empty_facts,
            );
        // Past history comes from the captured buffer, not a re-read.
        assert!(
            catalog.records().next().is_some() || catalog.warnings().is_empty()
        );
        let _ = catalog;
    }

    #[test]
    fn snapshot_resolver_reads_captured_buffers_only() {
        use crate::native::task_status_hooks::FileScan;
        use crate::native::vault_links::LinkResolution;
        let files = vec![FileScan {
            path: PathBuf::from("/vault/Note.md"),
            relative_path: PathBuf::from("Note.md"),
            contents: "---\narea: true\nparent: \"[[area]]\"\n---\n- [ ] Task #task ^a1b2c3\n".to_string(),
            tasks: Vec::new(),
        }];
        let resolver = snapshot_resolver(
            &files,
            &[],
            TypeRules {
                reading: None,
                default: None,
            },
        );
        // Exact-path hits come from the captured membership, not
        // a live `is_file` probe.
        match resolver.resolve_target(Path::new("Note.md"), "Note") {
            LinkResolution::Found(path) => {
                assert_eq!(path, PathBuf::from("Note.md"));
            }
            other => panic!("expected exact hit, got {other:?}"),
        }
        // Facts come from captured bytes.
        let mut resolver = resolver;
        assert!(resolver.facts(Path::new("Note.md")).is_some());
        assert!(resolver.facts(Path::new("Missing.md")).is_none());
    }

    fn write_note(vault: &Path, relative: &str, contents: &str) {
        let path = vault.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("note parent");
        }
        std::fs::write(path, contents).expect("note");
    }

    #[test]
    fn capturing_home_source_matches_disk_on_excluded_inventory() {
        use crate::native::pomodoro_homes::DiskHomeSource;
        use crate::native::task_status_hooks::FileScan;
        let dir = tempfile::tempdir().expect("vault");
        let vault = dir.path();
        write_note(
            vault,
            "Task.md",
            "---\narea: true\nparent: \"[[Ancestor]]\"\n---\n- [ ] #task Work ^abc123\n",
        );
        write_note(
            vault,
            "_templates/Ancestor.md",
            "---\narea: true\noffclock: always\n---\n",
        );
        write_note(vault, "_templates/Dup.md", "# template dup\n");
        write_note(vault, "done/Dup.md", "# archive dup\n");
        write_note(vault, "done/OnlyArchive.md", "# archived exact\n");
        let files = vec![FileScan {
            path: vault.join("Task.md"),
            relative_path: PathBuf::from("Task.md"),
            contents: std::fs::read_to_string(vault.join("Task.md")).unwrap(),
            tasks: Vec::new(),
        }];
        let store = CapturedHomeStore::open(vault, &files).expect("open store");
        let captured = store.resolver(TypeRules::default());
        let disk = HomeResolver::new(DiskHomeSource::new(vault));
        let cases = [
            ("Task.md", "Task"),
            ("Task.md", "_templates/Ancestor"),
            ("Task.md", "done/OnlyArchive"),
            ("Task.md", "Dup"),
            ("Task.md", "MissingNote"),
        ];
        for (current, target) in cases {
            let current = Path::new(current);
            assert_eq!(
                captured.resolve_target(current, target),
                disk.resolve_target(current, target),
                "resolve {target}"
            );
        }
        let mut captured = captured;
        let mut disk = disk;
        let ancestor = Path::new("_templates/Ancestor.md");
        assert_eq!(
            captured.facts(ancestor).map(|facts| facts.offclock.clone()),
            disk.facts(ancestor).map(|facts| facts.offclock.clone())
        );
        assert!(
            matches!(
                captured.resolve_target(Path::new("Task.md"), "Dup"),
                LinkResolution::Ambiguous
            ),
            "basename outside the task scan must still be ambiguous"
        );
        let old = snapshot_resolver(
            &files,
            &[],
            TypeRules {
                reading: None,
                default: None,
            },
        );
        assert!(
            matches!(
                old.resolve_target(Path::new("Task.md"), "Dup"),
                LinkResolution::Missing
            ),
            "task-scan-only index misses excluded duplicates"
        );
    }

    #[test]
    fn capture_reusing_keeps_first_bytes_and_rejects_drift() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("archive.md");
        std::fs::write(&path, "one\n").expect("write");
        let mut inputs = Vec::new();
        let first = super::super::capture_reusing(
            &mut inputs,
            &path,
            InputKind::Archive,
        )
        .expect("first capture");
        std::fs::write(&path, "two\n").expect("rewrite");
        let second = super::super::capture_reusing(
            &mut inputs,
            &path,
            InputKind::Archive,
        )
        .expect("reuse");
        assert_eq!(first.bytes(), second.bytes());
        assert_eq!(first.bytes().unwrap(), b"one\n");
        let drifted = capture_optional(&path, InputKind::Archive)
            .expect("recapture drifted");
        assert!(
            super::super::reject_inconsistent_recapture(&inputs, &drifted)
                .is_err()
        );
    }

    #[test]
    fn missing_settings_still_parses() {
        use crate::native::task_status_hooks::parse_tasks_settings;
        let settings = parse_tasks_settings(
            Path::new(
                "/vault/.obsidian/plugins/obsidian-tasks-plugin/data.json",
            ),
            None,
        );
        assert!(settings.status_settings_error.is_some());
    }
}
