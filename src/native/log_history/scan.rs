use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    time::Duration,
};

use chrono::NaiveDateTime;

use crate::native::{
    capture_dependency_tasks, env as bob_env,
    task_status_hooks::canonical_daily_date,
    vault_cache::{self, CacheError},
};

use super::{
    parse::{self, LogUse},
    rank,
    snapshot::{now_unix, SnapshotFile},
    Excluded, LogCatalog, LogKind, Phrase,
};

const NAMESPACE: &str = "log-recall-facts";
const SCHEMA: u32 = 1;
const INPUT: &[u8] = b"log-recall-facts-v2";

/// Whether a load may update Bob's cache files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheAccess {
    ReadWrite,
    ReadOnly,
}

pub(crate) fn load(
    vault: &Path,
    max_age: Option<Duration>,
    access: CacheAccess,
) -> io::Result<LogCatalog> {
    if !vault.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("vault directory does not exist: {}", vault.display()),
        ));
    }
    // The walker reports nested directory failures as warnings. Fail if
    // even the vault root cannot be opened.
    fs::read_dir(vault)?;
    let now = bob_env::current_datetime();
    let today = now.date();
    let snapshot = SnapshotFile::locate(vault);
    if let Some(max_age) = max_age
        && let Some(snapshot) = &snapshot
        && let Some(catalog) = snapshot.read(today, max_age)
    {
        return Ok(catalog);
    }

    let (mut paths, mut warnings) =
        capture_dependency_tasks::vault_note_paths(vault);
    paths.sort();
    let absolute = paths
        .iter()
        .map(|relative| vault.join(relative))
        .collect::<Vec<_>>();
    let load_facts = match access {
        CacheAccess::ReadWrite => vault_cache::load_namespace_lenient,
        CacheAccess::ReadOnly => vault_cache::load_namespace_lenient_read_only,
    };
    let (mut facts, errors) =
        load_facts(vault, &absolute, NAMESPACE, SCHEMA, INPUT, parse_note)
            .map_err(|error| error.error)?;
    warnings.extend(errors.iter().map(|error| note_warning(vault, error)));
    warnings.truncate(8);

    let mut all_uses = Vec::new();
    let mut excluded_by_note: BTreeMap<LogKind, Excluded> = BTreeMap::new();
    // Path order decides which copy of a repeated entry keeps its spelling.
    for relative in &paths {
        let name = capture_dependency_tasks::display_path(relative);
        for scan in facts.remove(&name).unwrap_or_default() {
            all_uses
                .extend(scan.uses.into_iter().map(|usage| usage.as_of(today)));
            for (kind, counts) in &scan.excluded {
                add_excluded(
                    excluded_by_note.entry(*kind).or_default(),
                    counts,
                );
            }
        }
    }
    let catalog = aggregate(all_uses, excluded_by_note, warnings, now);
    if access == CacheAccess::ReadWrite
        && let Some(snapshot) = snapshot
    {
        snapshot.write(today, &catalog);
    }
    Ok(catalog)
}

/// One note's facts, or none when it holds no log entries.
fn parse_note(
    path: &Path,
    relative: &str,
    bytes: &[u8],
) -> Result<Vec<parse::NoteScan>, CacheError> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        CacheError::new(path, io::Error::new(io::ErrorKind::InvalidData, error))
    })?;
    let scan =
        parse::scan_note(text, canonical_daily_date(Path::new(relative)));
    Ok((!scan.is_empty()).then_some(scan).into_iter().collect())
}

fn note_warning(vault: &Path, error: &CacheError) -> String {
    let name = capture_dependency_tasks::display_path(
        error.path.strip_prefix(vault).unwrap_or(&error.path),
    );
    if error.error.kind() == io::ErrorKind::InvalidData {
        format!("skipping non-UTF8 note {name}")
    } else {
        format!("skipping unreadable note {name}: {}", error.error)
    }
}

fn aggregate(
    uses: Vec<LogUse>,
    mut excluded: BTreeMap<LogKind, Excluded>,
    warnings: Vec<String>,
    now: NaiveDateTime,
) -> LogCatalog {
    let mut seen = BTreeSet::new();
    let mut groups: BTreeMap<(LogKind, String), PhraseBuild> = BTreeMap::new();
    for usage in uses {
        let identity = (usage.kind, usage.stamp.clone(), usage.key.clone());
        if !seen.insert(identity) {
            excluded.entry(usage.kind).or_default().copies += 1;
            continue;
        }
        let group = groups.entry((usage.kind, usage.key.clone())).or_default();
        group.uses += 1;
        group.score += score_use(&usage, now);
        if usage.sort_key > group.sort_key {
            group.text = usage.text;
            group.last_used = usage.last_used;
            group.sort_key = usage.sort_key;
        } else if usage.sort_key == group.sort_key && usage.text < group.text {
            group.text = usage.text;
        }
    }

    let mut by_kind: BTreeMap<LogKind, Vec<(String, PhraseBuild)>> =
        BTreeMap::new();
    for ((kind, key), phrase) in groups {
        by_kind.entry(kind).or_default().push((key, phrase));
    }
    let mut phrases = BTreeMap::new();
    for kind in LogKind::ALL {
        let rows = by_kind.entry(kind).or_default();
        rows.sort_by(|(left_key, left), (right_key, right)| {
            right
                .sort_key
                .cmp(&left.sort_key)
                .then_with(|| right.score.total_cmp(&left.score))
                .then_with(|| left_key.cmp(right_key))
        });
        phrases.insert(
            kind,
            rows.iter()
                .enumerate()
                .map(|(recency_rank, (key, row))| Phrase {
                    text: row.text.clone(),
                    key: key.clone(),
                    uses: row.uses,
                    last_used: row.last_used.clone(),
                    score: row.score,
                    recency_rank,
                })
                .collect(),
        );
        excluded.entry(kind).or_default();
    }
    LogCatalog {
        phrases,
        excluded,
        warnings,
        scanned_unix: now_unix(),
    }
}

#[derive(Debug, Default)]
struct PhraseBuild {
    text: String,
    last_used: String,
    sort_key: String,
    uses: u64,
    score: f64,
}

fn score_use(usage: &LogUse, now: NaiveDateTime) -> f64 {
    let datetime =
        NaiveDateTime::parse_from_str(&usage.sort_key, "%Y-%m-%d %H:%M")
            .unwrap_or(now);
    let age_days = now.signed_duration_since(datetime).num_seconds().max(0)
        as f64
        / 86_400.0;
    rank::use_score(age_days)
}

fn add_excluded(target: &mut Excluded, source: &Excluded) {
    target.machine = target.machine.saturating_add(source.machine);
    target.blank = target.blank.saturating_add(source.blank);
    target.too_long = target.too_long.saturating_add(source.too_long);
    target.copies = target.copies.saturating_add(source.copies);
    target.unparsed = target.unparsed.saturating_add(source.unparsed);
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn every_kind_scores_minute_age_with_the_shared_path() {
        let now = NaiveDate::from_ymd_opt(2026, 11, 28)
            .unwrap()
            .and_hms_opt(14, 32, 0)
            .unwrap();
        let expected = rank::use_score(1.0 / 24.0);
        for kind in LogKind::ALL {
            let usage = LogUse {
                kind,
                stamp: "2026-11-28 13:32".into(),
                text: "phrase".into(),
                key: "phrase".into(),
                last_used: "2026-11-28 13:32".into(),
                sort_key: "2026-11-28 13:32".into(),
                transition_date: None,
            };
            assert!((score_use(&usage, now) - expected).abs() < f64::EPSILON);
        }
    }
}
