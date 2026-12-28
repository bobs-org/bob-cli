use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::NaiveDate;
use serde::Deserialize;

use crate::native::env::TestEnvGuard;

use super::{
    classify::{self, is_machine_text},
    load, parse, rank, Excluded, LogKind, Phrase,
};

#[derive(Debug, Deserialize)]
struct Vectors {
    version: u32,
    source: String,
    normalize: Vec<NormalizeCase>,
    rank: Vec<RankCase>,
    machine_samples: Vec<Sample>,
    human_samples: Vec<String>,
    #[serde(default)]
    gap_scan: Vec<GapScanCase>,
}

#[derive(Debug, Deserialize)]
struct GapScanCase {
    name: String,
    daily_date: Option<String>,
    note: String,
    expected: Vec<GapExpectedUse>,
    expected_excluded: GapExpectedExcluded,
}

#[derive(Debug, Deserialize)]
struct GapExpectedUse {
    text: String,
    key: String,
    last_used: String,
}

#[derive(Debug, Deserialize)]
struct GapExpectedExcluded {
    machine: usize,
    blank: usize,
    too_long: usize,
    copies: usize,
    unparsed: usize,
}

#[derive(Debug, Deserialize)]
struct NormalizeCase {
    name: String,
    input: String,
    expected: String,
}

#[derive(Debug, Deserialize)]
struct RankCase {
    name: String,
    query: String,
    catalog: Vec<RankPhrase>,
    #[serde(default)]
    overlay: Vec<Overlay>,
    expected: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RankPhrase {
    text: String,
    key: String,
    score: f64,
    recency_rank: usize,
}

#[derive(Debug, Deserialize)]
struct Overlay {
    key: String,
    text: String,
    at: String,
}

#[derive(Debug, Deserialize)]
struct Sample {
    kind: String,
    source: String,
    text: String,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/log_recall/vectors.json"
    ))
    .expect("log recall vectors")
}

#[test]
fn shared_normalization_and_rank_vectors_match() {
    let vectors = vectors();
    assert_eq!(vectors.version, 1);
    assert_eq!(vectors.source, "tests/fixtures/log_recall/vectors.json");
    for case in vectors.normalize {
        assert_eq!(
            rank::normalize(&case.input),
            case.expected,
            "{}",
            case.name
        );
    }
    for case in vectors.rank {
        let phrases = apply_overlay(case.catalog, case.overlay);
        let actual = rank::rank(&phrases, Some(&case.query));
        assert_eq!(
            actual
                .iter()
                .map(|row| row.phrase.key.as_str())
                .collect::<Vec<_>>(),
            case.expected.iter().map(String::as_str).collect::<Vec<_>>(),
            "{}",
            case.name
        );
    }
}

fn apply_overlay(
    catalog: Vec<RankPhrase>,
    mut overlay: Vec<Overlay>,
) -> Vec<Phrase> {
    overlay.sort_by(|left, right| left.at.cmp(&right.at));
    let offset = overlay.len();
    let mut phrases = catalog
        .into_iter()
        .map(|row| Phrase {
            text: row.text,
            key: row.key,
            uses: 1,
            last_used: "2026-11-19".into(),
            score: row.score,
            recency_rank: row.recency_rank + offset,
        })
        .collect::<Vec<_>>();
    for (index, entry) in overlay.into_iter().enumerate() {
        let recency_rank = offset - index - 1;
        if let Some(existing) =
            phrases.iter_mut().find(|phrase| phrase.key == entry.key)
        {
            existing.text = entry.text;
            existing.recency_rank = recency_rank;
        } else {
            phrases.push(Phrase {
                text: entry.text,
                key: entry.key,
                uses: 1,
                last_used: "2026-11-19".into(),
                score: 1.0,
                recency_rank,
            });
        }
    }
    phrases
}

#[test]
fn machine_registry_samples_are_filtered_and_human_samples_survive() {
    let vectors = vectors();
    let registry = classify::machine_writers();
    for writer in &registry {
        assert!(
            is_machine_text(&writer.sample),
            "{}: {}",
            writer.helper,
            writer.sample
        );
    }
    let registered_samples = registry
        .iter()
        .map(|writer| writer.sample.as_str())
        .collect::<BTreeSet<_>>();
    let vector_samples = vectors
        .machine_samples
        .iter()
        .map(|sample| sample.text.as_str())
        .collect::<BTreeSet<_>>();
    for writer in &registry {
        assert!(
            vector_samples.contains(writer.sample.as_str()),
            "writer sample is missing from shared vectors: {} ({})",
            writer.sample,
            writer.source
        );
        let sample = vectors
            .machine_samples
            .iter()
            .find(|sample| sample.text == writer.sample)
            .expect("writer vector sample");
        assert_eq!(sample.kind, writer.kind.as_str(), "{}", writer.source);
    }
    for sample in &vectors.machine_samples {
        assert!(
            is_machine_text(&sample.text),
            "{} ({})",
            sample.text,
            sample.source
        );
        assert!(
            registered_samples.contains(sample.text.as_str()),
            "vector sample is absent from writer registry: {}",
            sample.text
        );
        assert!(LogKind::ALL.iter().any(|kind| kind.as_str() == sample.kind));
    }
    for sample in &vectors.human_samples {
        assert!(
            !is_machine_text(sample),
            "human vector classified as machine: {sample}"
        );
    }
}

#[test]
fn every_native_managed_log_writer_call_site_is_registered() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let native = root.join("src/native");
    let mut files = Vec::new();
    collect_rust_files(&native, &mut files);
    let expected = classify::writer_call_sites()
        .iter()
        .map(|(helper, path)| ((*helper).to_string(), (*path).to_string()))
        .collect::<BTreeSet<_>>();
    let registry = classify::machine_writers();
    for (helper, path) in &expected {
        assert!(
            registry
                .iter()
                .any(|writer| writer.helper == helper.as_str()
                    && writer.source == path),
            "writer call site {path}::{helper} has no registry sample"
        );
    }
    let mut found = BTreeSet::new();
    for file in files {
        let relative = file
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if relative.starts_with("src/native/log_history/") {
            continue;
        }
        let source = fs::read_to_string(&file).expect("Rust source");
        let lines = source.lines().collect::<Vec<_>>();
        let test_module_start =
            lines.iter().enumerate().find_map(|(index, line)| {
                if line.trim() != "#[cfg(test)]" {
                    return None;
                }
                lines[index + 1..]
                    .iter()
                    .find(|next| !next.trim().is_empty())
                    .filter(|next| next.trim_start().starts_with("mod tests"))
                    .map(|_| index)
            });
        let production = &lines[..test_module_start.unwrap_or(lines.len())];
        for line in production {
            if line.contains("fn ") {
                continue;
            }
            for (helper, _) in &expected {
                let call = if helper == "cancel_reason" {
                    line.contains(".cancel_reason(")
                } else {
                    line.contains(&format!("{helper}("))
                };
                if call {
                    found.insert((helper.clone(), relative.clone()));
                }
            }
        }
    }
    assert_eq!(found, expected, "a managed-log writer call site changed; update the writer registry and samples");
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("source directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension() == Some(OsStr::new("rs")) {
            out.push(path);
        }
    }
}

#[test]
fn parses_direct_children_and_all_four_log_kinds() {
    let text = concat!(
        "- [ ] Work task ^work\r\n",
        "  - 🛠️ **WORK LOG**\r\n",
        "    - *2026-11-19 10:00* —   Athena   Agent  \r\n",
        "      - detail is not a phrase\r\n",
        "- [ ] Schedule task ^schedule\r\n",
        "  - 🗓️ **SCHEDULE LOG**\r\n",
        "    - *2026-11-22 → 2026-11-18* — Move it\r\n",
        "- [ ] Rotten task ^rotten\r\n",
        "  - 🥀 **ROTTEN LOG**\r\n",
        "    - *2026-11-18* — Keep · the middle · kept 3× in Next\r\n",
        "- [-] Cancel task ^cancel\r\n",
        "  - ❌ **CANCEL LOG**\r\n",
        "    - *2026-11-17* — Follow up\r\n",
        "- [ ] Unmanaged task ^unmanaged\r\n",
        "  - 🛠️ **WORK LOG IN PROGRESS**\r\n",
        "    - *2026-11-19 09:00* — Ignore me\r\n",
        "```md\r\n",
        "- [ ] Fenced task ^fenced\r\n",
        "  - 🛠️ **WORK LOG**\r\n",
        "    - *2026-11-19 08:00* — Ignore me\r\n",
        "```\r\n",
    );
    let scan = parse::scan_note(text, None);
    assert_eq!(scan.uses.len(), 4);
    assert!(scan.uses.iter().any(
        |entry| entry.kind == LogKind::Work && entry.key == "athena agent"
    ));
    assert!(scan.uses.iter().any(|entry| entry.kind == LogKind::Schedule
        && entry.last_used == "2026-11-18"));
    assert!(scan.uses.iter().any(|entry| entry.kind == LogKind::Rotten
        && entry.text == "Keep · the middle"));
    assert!(
        scan.uses
            .iter()
            .any(|entry| entry.kind == LogKind::Cancel
                && entry.key == "follow up")
    );
}

#[test]
fn an_agent_log_offers_no_phrases() {
    let text = concat!(
        "- [ ] First ^first\n",
        "  - 🛠️ **WORK LOG**\n",
        "    - *2026-12-28 09:00* — my own words\n",
        "  - 🤖 **AGENT LOG**\n",
        "    - *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]] · its words\n",
        "      - **Check:** Open the samples.\n",
    );
    let scan = parse::scan_note(text, None);
    let keys: Vec<_> = scan.uses.iter().map(|entry| &entry.key).collect();
    assert_eq!(keys, ["my own words"]);
}

#[test]
fn a_log_ends_at_the_next_item_no_deeper_than_its_marker() {
    let text = concat!(
        "- [ ] First ^first\n",
        "  - 🛠️ **WORK LOG**\n",
        "    - *2026-11-19 10:00* — first entry\n",
        "\n",
        "Prose between the tasks.\n",
        "```sase\n",
        "- Sibling example\n",
        "    - *2026-11-19 08:00* — fake child\n",
        "```\n",
        "\n",
        "      - *2026-11-19 09:00* — deeper first child\n",
        "    - *2026-11-19 08:00* — after prose\n",
        "  - Sibling bullet\n",
        "    - *2026-11-19 07:00* — belongs to the sibling\n",
        "- [ ] Second ^second\n",
        "  - 🛠️ **WORK LOG**\n",
        "\t\t\t- *2026-11-19 06:00* — tab indented\n",
    );
    let keys = parse::scan_note(text, None)
        .uses
        .into_iter()
        .map(|entry| entry.key)
        .collect::<Vec<_>>();
    assert_eq!(keys, ["first entry", "after prose", "tab indented"]);
}

#[test]
fn parent_lookups_grow_with_entries_not_with_tasks_times_lines() {
    let lookups = |tasks: usize| {
        let text = "- [ ] Task\n  - 🛠️ **WORK LOG**\n    - *2026-11-19 10:00* — entry\n"
            .repeat(tasks);
        let (scan, lookups) = parse::scan_note_counted(&text, None);
        assert_eq!(scan.uses.len(), tasks);
        lookups
    };
    assert_eq!(lookups(50), 50);
    assert_eq!(lookups(200), 200);
}

#[test]
fn reads_stamped_and_legacy_task_log_entries() {
    let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
    let text = concat!(
        "- [ ] Work ^work\n",
        "  - 🛠️ **WORK LOG**\n",
        "    - *2026-11-28 14:32* — Minute work\n",
        "    - *2026-10-25* — Legacy work\n",
        "- [ ] Schedule ^schedule\n",
        "  - 🗓️ **SCHEDULE LOG**\n",
        "    - *2026-11-28 14:32 · 2026-11-18 → 2026-12-02* — Waiting on Ada\n",
        "    - *2026-11-28 14:32 · 2026-12-01* — One-sided date\n",
        "    - *2026-11-28 14:32* — No transition\n",
        "    - *2026-12-05 → 2026-12-09* — Legacy future range\n",
        "    - *2026-11-06* — Legacy date\n",
        "- [ ] Rotten ^rotten\n",
        "  - 🥀 **ROTTEN LOG**\n",
        "    - *2026-11-28 14:32* — Kept · kept 2× in Next\n",
        "    - *2026-10-25* — Legacy kept · kept 1× in Ready\n",
        "- [-] Cancel ^cancel\n",
        "  - ❌ **CANCEL LOG**\n",
        "    - *2026-11-28 14:32* — Minute cancel\n",
        "    - *2026-10-25* — Legacy cancel\n",
    );
    let uses = parse::scan_note(text, None)
        .uses
        .into_iter()
        .map(|entry| entry.as_of(today))
        .collect::<Vec<_>>();
    let entry = |kind, key: &str| {
        uses.iter()
            .find(|entry| entry.kind == kind && entry.key == key)
            .expect("log entry")
    };

    assert_eq!(
        entry(LogKind::Work, "minute work").last_used,
        "2026-11-28 14:32"
    );
    assert_eq!(
        entry(LogKind::Work, "legacy work").sort_key,
        "2026-10-25 00:00"
    );
    assert_eq!(
        entry(LogKind::Schedule, "waiting on ada").last_used,
        "2026-11-28 14:32"
    );
    assert_eq!(
        entry(LogKind::Schedule, "waiting on ada").sort_key,
        "2026-11-28 14:32"
    );
    assert_eq!(
        entry(LogKind::Schedule, "one-sided date").last_used,
        "2026-11-28 14:32"
    );
    assert_eq!(
        entry(LogKind::Schedule, "no transition").last_used,
        "2026-11-28 14:32"
    );
    assert_eq!(
        entry(LogKind::Schedule, "legacy future range").last_used,
        "2026-11-28"
    );
    assert_eq!(
        entry(LogKind::Schedule, "legacy date").last_used,
        "2026-11-06"
    );
    assert_eq!(entry(LogKind::Rotten, "kept").last_used, "2026-11-28 14:32");
    assert_eq!(
        entry(LogKind::Rotten, "legacy kept").last_used,
        "2026-10-25"
    );
    assert_eq!(
        entry(LogKind::Cancel, "minute cancel").last_used,
        "2026-11-28 14:32"
    );
    assert_eq!(
        entry(LogKind::Cancel, "legacy cancel").last_used,
        "2026-10-25"
    );
}

#[test]
fn cached_facts_keep_a_legacy_schedule_date_past_today() {
    let text = concat!(
        "- [ ] Schedule ^schedule\n",
        "  - 🗓️ **SCHEDULE LOG**\n",
        "    - *2026-12-05 → 2026-12-09* — Legacy future range\n",
    );
    let scan = parse::scan_note(text, None);
    let stored = serde_json::to_string(&scan).unwrap();
    let loaded: parse::NoteScan = serde_json::from_str(&stored).unwrap();
    let last_used = |day| {
        let today = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let entry = loaded.uses[0].clone().as_of(today);
        assert_eq!(entry.sort_key, format!("{} 00:00", entry.last_used));
        entry.last_used
    };
    assert_eq!(last_used(3), "2026-12-03");
    assert_eq!(last_used(4), "2026-12-04");
    assert_eq!(last_used(5), "2026-12-05");
    assert_eq!(last_used(6), "2026-12-05");
}

#[test]
fn every_log_kind_reports_minute_precision() {
    for kind in LogKind::ALL {
        assert_eq!(kind.recency_precision(), "minute", "{kind:?}");
    }
}

#[test]
fn rejects_noncanonical_minute_stamps_in_log_entries() {
    let text = concat!(
        "- [ ] Work ^work\n",
        "  - 🛠️ **WORK LOG**\n",
        "    - *2026-11-28 9:05* — short hour\n",
        "    - *2026-11-28 14:32:10* — seconds\n",
        "    - *2026-11-28T14:32* — T separator\n",
        "- [ ] Schedule ^schedule\n",
        "  - 🗓️ **SCHEDULE LOG**\n",
        "    - *2026-11-28 9:05 · 2026-11-06* — short hour\n",
    );
    let scan = parse::scan_note(text, None);
    assert!(scan.uses.is_empty());
    assert_eq!(scan.excluded[&LogKind::Work].unparsed, 3);
    assert_eq!(scan.excluded[&LogKind::Schedule].unparsed, 1);
}

#[test]
fn excludes_machine_blank_overlong_and_unparsed_entries() {
    let long = "x".repeat(201);
    let text = format!(
        "- [ ] Task ^t\n  - 🛠️ **WORK LOG**\n    - *2026-11-19 10:00* — 🎲 automatic\n    - *2026-11-19 09:00* —   \n    - *2026-11-19 08:00* — {long}\n    - malformed log row\n"
    );
    let scan = parse::scan_note(&text, None);
    let counts = scan.excluded.get(&LogKind::Work).unwrap();
    assert_eq!(counts.machine, 1);
    assert_eq!(counts.blank, 1);
    assert_eq!(counts.too_long, 1);
    assert_eq!(counts.unparsed, 1);
}

#[test]
fn rotten_writer_tails_are_removed_only_at_the_end() {
    assert_eq!(parse::strip_rotten_writer_tail("A · kept 2×"), "A");
    assert_eq!(parse::strip_rotten_writer_tail("A · kept 2× at P1"), "A");
    assert_eq!(parse::strip_rotten_writer_tail("A · kept in Next"), "A");
    assert_eq!(
        parse::strip_rotten_writer_tail("A · stayed at P2 after 3 keeps"),
        "A"
    );
    assert_eq!(
        parse::strip_rotten_writer_tail("A · kept 2× then more"),
        "A · kept 2× then more"
    );
}

#[test]
fn log_scanner_deduplicates_copies_and_refreshes_without_a_ttl() {
    let vault = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let _env = TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache.path().as_os_str())),
        (
            "BOB_CONFIG_FILE",
            Some(OsStr::new("/nonexistent/log-recall-test.yml")),
        ),
    ]);
    fs::create_dir_all(vault.path().join("done")).unwrap();
    let body = "- [ ] Task ^t\n  - 🛠️ **WORK LOG**\n    - *2026-11-19 10:00* — Keep this\n";
    fs::write(vault.path().join("a.md"), body).unwrap();
    fs::write(vault.path().join("done/b.md"), body).unwrap();
    let first = load(vault.path(), None).unwrap();
    assert_eq!(first.phrases_for(LogKind::Work)[0].uses, 1);
    assert_eq!(first.excluded_for(LogKind::Work).copies, 1);

    let changed = "- [ ] Task ^t\n  - 🛠️ **WORK LOG**\n    - *2026-11-19 11:00* — Fresh phrase\n";
    fs::write(vault.path().join("a.md"), changed).unwrap();
    fs::write(vault.path().join("done/b.md"), changed).unwrap();
    // This is the optional stale snapshot path used by keystroke callers.
    let cache_dir = cache.path().join("bob-cli/log-history");
    let had_cached_catalog = fs::read_dir(&cache_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| entry.path().extension() == Some(OsStr::new("json")));
    let within_ttl = load(vault.path(), Some(Duration::from_secs(30))).unwrap();
    let expected_phrase = if had_cached_catalog {
        "keep this"
    } else {
        // Another in-process completion may hold the read-only guard while
        // this test runs, in which case the initial scan is deliberately not
        // persisted and the TTL lookup must scan the edited note.
        "fresh phrase"
    };
    assert!(within_ttl
        .phrases_for(LogKind::Work)
        .iter()
        .any(|row| row.key == expected_phrase));
    // The CLI path has no TTL and sees the edit immediately.
    let refreshed = load(vault.path(), None).unwrap();
    assert!(refreshed
        .phrases_for(LogKind::Work)
        .iter()
        .any(|row| row.key == "fresh phrase"));
    assert!(!refreshed
        .phrases_for(LogKind::Work)
        .iter()
        .any(|row| row.key == "keep this"));

    if let Some(cache_file) = fs::read_dir(&cache_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .find(|entry| entry.path().extension() == Some(OsStr::new("json")))
        .map(|entry| entry.path())
    {
        fs::write(&cache_file, "corrupt").unwrap();
        let rebuilt =
            load(vault.path(), Some(Duration::from_secs(30))).unwrap();
        assert!(rebuilt
            .phrases_for(LogKind::Work)
            .iter()
            .any(|row| row.key == "fresh phrase"));
    }
}

#[test]
fn shared_vectors_have_distinct_match_tiers() {
    let phrases = vec![
        phrase("exact", "ag", 0, 0.1),
        phrase("prefix", "agent", 3, 0.2),
        phrase("word", "athena agent", 0, 0.1),
        phrase("substring", "flagship", 2, 4.0),
    ];
    let ranked = rank::rank(&phrases, Some("ag"));
    assert_eq!(
        ranked.iter().map(|row| row.matched).collect::<Vec<_>>(),
        [
            Some(super::MatchKind::Exact),
            Some(super::MatchKind::Prefix),
            Some(super::MatchKind::Word),
            Some(super::MatchKind::Substring),
        ]
    );
}

fn phrase(text: &str, key: &str, recency_rank: usize, score: f64) -> Phrase {
    Phrase {
        text: text.into(),
        key: key.into(),
        uses: 1,
        last_used: "2026-11-19".into(),
        score,
        recency_rank,
    }
}

#[test]
fn shared_gap_scan_vectors_match() {
    let vectors = vectors();
    assert!(!vectors.gap_scan.is_empty(), "gap_scan must carry cases");
    for case in &vectors.gap_scan {
        let daily_date = case.daily_date.as_deref().map(|date| {
            NaiveDate::parse_from_str(date, "%Y-%m-%d").expect("gap daily_date")
        });
        let scan = parse::scan_note(&case.note, daily_date);
        let gap_uses = scan
            .uses
            .iter()
            .filter(|entry| entry.kind == LogKind::Gap)
            .collect::<Vec<_>>();
        assert_eq!(
            gap_uses.len(),
            case.expected.len(),
            "{}: gap use count",
            case.name
        );
        for (entry, expected) in gap_uses.iter().zip(case.expected.iter()) {
            assert_eq!(entry.text, expected.text, "{}: text", case.name);
            assert_eq!(entry.key, expected.key, "{}: key", case.name);
            assert_eq!(
                entry.last_used, expected.last_used,
                "{}: last_used",
                case.name
            );
            assert_eq!(
                entry.sort_key, expected.last_used,
                "{}: sort_key",
                case.name
            );
            assert_eq!(entry.stamp, expected.last_used, "{}: stamp", case.name);
        }
        let excluded: Excluded = scan
            .excluded
            .get(&LogKind::Gap)
            .cloned()
            .unwrap_or_default();
        assert_eq!(
            excluded.machine, case.expected_excluded.machine,
            "{}: machine",
            case.name
        );
        assert_eq!(
            excluded.blank, case.expected_excluded.blank,
            "{}: blank",
            case.name
        );
        assert_eq!(
            excluded.too_long, case.expected_excluded.too_long,
            "{}: too_long",
            case.name
        );
        assert_eq!(
            excluded.copies, case.expected_excluded.copies,
            "{}: copies",
            case.name
        );
        assert_eq!(
            excluded.unparsed, case.expected_excluded.unparsed,
            "{}: unparsed",
            case.name
        );
        if case.name == "gap rows need a canonical daily note" {
            // Marker entries still scan without a daily date; only gap rows
            // are gated.
            assert_eq!(scan.uses.len(), 1, "work entry still scans");
            assert_eq!(scan.uses[0].kind, LogKind::Work);
        }
        if case.name == "work and gap phrases stay in their own kind" {
            let work = scan
                .uses
                .iter()
                .find(|entry| entry.kind == LogKind::Work)
                .expect("work phrase");
            assert_eq!(work.key, "shared phrase");
            assert_ne!(work.last_used, gap_uses[0].last_used);
        }
    }
}

#[test]
fn log_scanner_returns_catalog_without_persisting_during_completion() {
    let vault = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let _env = TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache.path().as_os_str())),
        (
            "BOB_CONFIG_FILE",
            Some(OsStr::new("/nonexistent/log-recall-readonly-test.yml")),
        ),
    ]);
    fs::create_dir_all(vault.path().join("2026")).unwrap();
    fs::write(
        vault.path().join("2026/20261119.md"),
        "## Gaps\n\n- **0845** Take a walk\n",
    )
    .unwrap();

    let cache_dir = cache.path().join("bob-cli/log-history");
    let read_only = {
        let _guard = crate::native::ob::enter_completion_read_only();
        let catalog = load(vault.path(), None).unwrap();
        assert_eq!(catalog.phrases_for(LogKind::Gap)[0].text, "Take a walk");
        assert!(
            !cache_dir.exists(),
            "read-only Log Recall created {}",
            cache_dir.display()
        );
        catalog
    };

    let refreshed = load(vault.path(), None).unwrap();
    assert_eq!(read_only.phrases, refreshed.phrases);
    assert_eq!(read_only.excluded, refreshed.excluded);
    assert_eq!(read_only.warnings, refreshed.warnings);
}

#[test]
fn gap_notes_scan_only_canonical_daily_notes_and_dedupe_copies() {
    let vault = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let _env = TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache.path().as_os_str())),
        (
            "BOB_CONFIG_FILE",
            Some(OsStr::new("/nonexistent/log-recall-gap-test.yml")),
        ),
    ]);
    fs::create_dir_all(vault.path().join("2026")).unwrap();
    // Two identical rows share one (kind, stamp, key): the second is a copy.
    // A matching Work Log entry keeps its own kind entry.
    fs::write(
        vault.path().join("2026/20261119.md"),
        concat!(
            "- [ ] Task ^work\n",
            "  - 🛠️ **WORK LOG**\n",
            "    - *2026-11-19 10:00* — shared phrase\n",
            "\n## Gaps\n\n",
            "- **0845** shared phrase\n",
            "- **0845** shared phrase\n",
        ),
    )
    .unwrap();
    // The same rows outside a canonical daily note never scan.
    fs::write(
        vault.path().join("scratch.md"),
        "## Gaps\n\n- **0845** shared phrase\n",
    )
    .unwrap();
    let catalog = load(vault.path(), None).unwrap();
    let gap = catalog.phrases_for(LogKind::Gap);
    assert_eq!(gap.len(), 1);
    assert_eq!(gap[0].key, "shared phrase");
    assert_eq!(gap[0].text, "shared phrase");
    assert_eq!(gap[0].uses, 1);
    assert_eq!(gap[0].last_used, "2026-11-19 08:45");
    assert_eq!(catalog.excluded_for(LogKind::Gap).copies, 1);
    let work = catalog.phrases_for(LogKind::Work);
    assert!(work.iter().any(|row| row.key == "shared phrase"));
    // A second load hits the versioned cache and keeps the gap catalog.
    let cached = load(vault.path(), None).unwrap();
    assert_eq!(cached.phrases_for(LogKind::Gap), gap);
}
