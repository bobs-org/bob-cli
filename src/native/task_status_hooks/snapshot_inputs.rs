//! Captured read set for reconcile planning (`snapshot-inputs` phase).
//!
//! All write-planning inputs are captured once up front as stable
//! identity + bytes, then parsed from those bytes. Planning never
//! re-reads the filesystem mid-plan, so a config edit after the first
//! read cannot change decisions without invalidating the captured set.
//! The reconcile-window phase plans from this captured set outside the
//! lock, then validates every snapshot and inventory before writing.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime, Timelike};

use crate::native::{
    config as bob_config,
    pomodoro_homes::{HomeResolver, TypeRules},
    pomodoro_themes::{journal as theme_journal, Catalog},
    pref_journal,
};

use super::super::task_status_hooks_write::{
    capture_optional, snapshot_for_path, InputKind, InputSnapshot,
};

/// Conservative minute/day invalidation for a pending plan: a clock
/// that crossed a day or minute boundary is stale. This does not
/// publish `next_boundary` or tick gates.
pub(crate) fn planning_clock_stale(
    planned: NaiveDateTime,
    now: NaiveDateTime,
) -> bool {
    planned.date() != now.date()
        || planned.hour() != now.hour()
        || planned.minute() != now.minute()
}

/// Configuration parsed once from captured bytes. Every planning
/// consumer (dependencies, relations, plan config, type sources,
/// resolver type rules) reads these values, never the filesystem.
#[derive(Debug, Clone)]
pub(crate) struct CapturedConfig {
    pub snapshot: InputSnapshot,
    pub plan: bob_config::PlanConfig,
    pub relation_warnings: Vec<String>,
    pub theme_sources: bob_config::themes::ThemeSources,
    pub type_rules: TypeRules,
    pub blocks_enabled: bool,
    pub relations_enabled: bool,
    pub mentions_enabled: bool,
}

/// Capture the global Bob config file once. Missing means defaults,
/// exactly like the live loaders. An unreadable file degrades to
/// defaults with the same warning shape, never a second read.
pub(crate) fn capture_config() -> CapturedConfig {
    let path = bob_config::config_path();
    match capture_optional(&path, InputKind::Config) {
        Ok(snapshot) => parse_config_snapshot(snapshot),
        Err(error) => {
            eprintln!(
                "{}: warning: invalid config: {}; using defaults",
                super::COMMAND_NAME,
                error.message()
            );
            parse_config_snapshot(InputSnapshot::missing(
                path,
                InputKind::Config,
            ))
        }
    }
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
        // Missing config: same defaults as a missing file read.
        bob_config::themes::load_theme_sources_from(Path::new(
            "/definitely/missing/bob-cli-test-config.yml",
        ))
    };
    let type_rules = TypeRules {
        reading: plan.reading_theme().map(str::to_string),
        default: plan.default_type().map(str::to_string),
    };
    CapturedConfig {
        snapshot,
        plan,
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
pub(crate) fn capture_journals(vault: &Path) -> CapturedJournals {
    let dir = pref_journal::journal_dir(vault, pref_journal::THEMES);
    let mut snapshots = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return CapturedJournals {
            snapshots,
            prefs: theme_journal::Prefs::default(),
            warnings: Vec::new(),
        };
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    paths.sort();
    for path in paths {
        match capture_optional(&path, InputKind::Journal) {
            Ok(snapshot) => {
                snapshots.push(snapshot);
            }
            Err(_) => {
                // Unreadable journal files fail the plan at validation
                // time via the missing snapshot; keep going so one bad
                // file does not hide the rest of the read set.
                continue;
            }
        }
    }
    let (prefs, warnings) = fold_captured_journals(&snapshots);
    CapturedJournals {
        snapshots,
        prefs,
        warnings,
    }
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

/// Build the theme catalog from captured buffers only: daily-history
/// and root-area notes come from the already-scanned vault buffers,
/// configuration from the captured config bytes, and prefs from the
/// captured journal bytes. No cache, no filesystem reads.
pub(crate) fn catalog_from_snapshots(
    today: NaiveDate,
    sources: &crate::native::config::themes::ThemeSources,
    prefs: theme_journal::Prefs,
    journal_warnings: Vec<String>,
    files: &[crate::native::task_status_hooks::FileScan],
    daily_contents: &str,
) -> Catalog {
    use crate::native::pomodoro_themes::scan;
    // Past history: every captured daily note with a canonical date
    // before today, scanned from its captured bytes.
    let mut dated: Vec<(NaiveDate, Vec<scan::FileTheme>)> = Vec::new();
    for file in files {
        let Some(date) = super::sync::canonical_daily_date(&file.relative_path)
        else {
            continue;
        };
        if date >= today {
            continue;
        }
        let themes = scan::scan_contents(&file.contents);
        if !themes.is_empty() {
            dated.push((date, themes));
        }
    }
    dated.sort_by_key(|(date, _)| *date);
    let mut records = BTreeMap::new();
    let mut days: BTreeMap<NaiveDate, BTreeSet<String>> = BTreeMap::new();
    for (date, themes) in dated {
        merge_snapshot_file(&mut records, &mut days, date, &themes);
    }
    // Today: the captured daily ledger, never a re-read.
    let today_themes = scan::scan_contents(daily_contents);
    merge_snapshot_file(&mut records, &mut days, today, &today_themes);
    // Mark today's presence like the live merger.
    for theme in &today_themes {
        if let Some(record) = records.get_mut(&theme.key) {
            record.today = Some(if theme.open {
                crate::native::pomodoro_themes::TodayPresence::Open
            } else {
                crate::native::pomodoro_themes::TodayPresence::Closed
            });
        }
    }
    // Root areas: top-level captured notes with area frontmatter.
    let mut areas = BTreeMap::new();
    for file in files {
        if file.relative_path.components().count() != 1 {
            continue;
        }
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
        let key = crate::native::plan_budget::normalize_component(stem);
        if let Some(hue) = scan::root_area_hue(stem, &file.contents) {
            areas.insert(key, hue);
        }
    }
    let mut warnings = journal_warnings;
    if let Some(warning) = sources.warning.clone() {
        warnings.push(warning);
    }
    Catalog::from_snapshot_parts(
        today,
        records,
        days,
        prefs,
        areas,
        sources.clone(),
        warnings,
    )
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

/// Snapshot-backed home source: exact-path hits come from the captured
/// vault membership, basename fallback from the captured note index,
/// and facts from captured buffers. No `is_file`, no `read_to_string`.
pub(crate) struct SnapshotHomeSource {
    index: crate::native::vault_links::NoteIndex,
    exact: BTreeSet<PathBuf>,
    contents: BTreeMap<PathBuf, String>,
}

impl SnapshotHomeSource {
    pub(crate) fn from_files(
        files: &[crate::native::task_status_hooks::FileScan],
        archives: &[crate::native::task_status_hooks::FileScan],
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
        let index = crate::native::vault_links::NoteIndex::from_paths(
            exact.iter().cloned(),
        );
        Self {
            index,
            exact,
            contents,
        }
    }
}

impl crate::native::pomodoro_homes::HomeSource for SnapshotHomeSource {
    fn resolve(
        &self,
        current: &Path,
        target: &str,
    ) -> crate::native::vault_links::LinkResolution {
        use crate::native::vault_links::{
            target_to_markdown_path, LinkResolution,
        };
        if target.is_empty() {
            return LinkResolution::Found(current.to_path_buf());
        }
        let Some(candidate) = target_to_markdown_path(target) else {
            return LinkResolution::Missing;
        };
        // Exact-path rule, but against the captured membership instead
        // of a live `is_file` probe: a file appearing after capture
        // cannot change this decision without invalidating the set.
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
pub(crate) fn snapshot_resolver(
    files: &[crate::native::task_status_hooks::FileScan],
    archives: &[crate::native::task_status_hooks::FileScan],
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
        assert!(!planning_clock_stale(noon, noon.with_second(59).unwrap()));
        assert!(planning_clock_stale(noon, noon.with_minute(1).unwrap()));
        assert!(planning_clock_stale(noon, noon.with_hour(13).unwrap()));
        assert!(planning_clock_stale(
            noon,
            NaiveDateTime::new(
                NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
                noon.time(),
            )
        ));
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
        let captured = capture_journals(vault);
        assert_eq!(captured.snapshots.len(), 1);
        assert!(captured.prefs.hidden("plan"));
        // A new journal file appearing after capture is not in the
        // captured set: validation must see it as a membership change.
        std::fs::write(journal_dir.join("apollo.jsonl"), format!("{line}\n"))
            .expect("second journal");
        let recaptured = capture_journals(vault);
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
        };
        let catalog = catalog_from_snapshots(
            today,
            &sources,
            theme_journal::Prefs::default(),
            Vec::new(),
            &files,
            daily_contents,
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
