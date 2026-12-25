//! Shared-vector coverage for the relation label vocabulary:
//! `tests/fixtures/relation_labels/vectors.json`.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};

use crate::native::{
    config::{relations::CancelLabel, DependentsPolicy, RelationsConfig},
    env::TestEnvGuard,
    task_relations::label::inverse_phrase,
};

use super::{
    count_label,
    journal::{self, EventPayload},
    relation_label_key,
    scan::{self, CACHE_VERSION},
    sort_spellings,
    standing::{standing, Standing},
    Catalog, HiddenFilter, LabelRecord, Prefs,
};

fn isolate_catalog_env(cache: &std::path::Path) -> TestEnvGuard {
    TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache.as_os_str())),
        (
            "BOB_CONFIG_FILE",
            Some(OsStr::new("/nonexistent/bob-cli-test-config.yml")),
        ),
    ])
}

#[test]
fn relation_scan_marks_only_written_paths_and_unchanged_sweep_skips_writes() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let vault = tempfile::tempdir().expect("vault");
    let _env = isolate_catalog_env(cache_home.path());
    let one = vault.path().join("one.md");
    let two = vault.path().join("two.md");
    fs::write(
        &one,
        "- [ ] Ship it #task ^a\n  - 🪢 **LINKS:** inspired by [[other#^x]]\n",
    )
    .expect("write first relation note");
    fs::write(
        &two,
        "- [ ] Build it #task ^b\n  - 🪢 **LINKS:** implements [[other#^y]]\n",
    )
    .expect("write second relation note");

    let initial = scan::load_scan(vault.path()).expect("cold scan").records;
    assert!(initial.contains_key("inspired by"));
    let one_reads = scan::test_note_scan_count(&one);
    let two_reads = scan::test_note_scan_count(&two);

    fs::write(
        &one,
        "- [ ] Ship it #task ^a\n  - 🪢 **LINKS:** motivated by [[other#^x]]\n",
    )
    .expect("edit first relation note");
    scan::mark_stale(vault.path(), &[PathBuf::from("one.md")]);
    let updated = scan::load_scan(vault.path()).expect("refresh scan").records;
    assert!(!updated.contains_key("inspired by"));
    assert!(updated.contains_key("motivated by"));
    assert_eq!(scan::test_note_scan_count(&one), one_reads + 1);
    assert_eq!(scan::test_note_scan_count(&two), two_reads);

    let cache_path = scan::cache_path(vault.path());
    let mut cache: serde_json::Value = serde_json::from_slice(
        &fs::read(&cache_path).expect("read relation cache"),
    )
    .expect("parse relation cache");
    cache["last_scan_unix"] = serde_json::json!(1);
    fs::write(
        &cache_path,
        serde_json::to_vec(&cache).expect("serialize aged relation cache"),
    )
    .expect("age relation cache");
    let writes = scan::test_cache_write_count(vault.path());
    scan::load_scan(vault.path()).expect("unchanged ttl sweep");
    assert_eq!(scan::test_cache_write_count(vault.path()), writes);
}

#[derive(Debug, Deserialize)]
struct Vectors {
    key: Vec<KeyCase>,
    catalog: Vec<CatalogCase>,
    fold: Vec<FoldCase>,
    listing: Vec<ListingCase>,
    standing: Vec<StandingCase>,
    closest: Vec<ClosestCase>,
    rank: Vec<RankCase>,
    inverse: Vec<InverseCase>,
}

/// A label some links use.
#[derive(Debug, Deserialize)]
struct UsedLabel {
    name: String,
    count: u64,
}

#[derive(Debug, Deserialize)]
struct ListingCase {
    name: String,
    labels: Vec<UsedLabel>,
    events: Vec<FoldEvent>,
    expected: Vec<ListedLabel>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
struct ListedLabel {
    key: String,
    name: String,
    count: u64,
    hidden: bool,
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StandingCase {
    name: String,
    label: String,
    labels: Vec<UsedLabel>,
    events: Vec<FoldEvent>,
    /// Labels with an effect in `config.yml`.
    effects: Vec<String>,
    expected: String,
    undescribed: bool,
}

#[derive(Debug, Deserialize)]
struct ClosestCase {
    name: String,
    typed: String,
    labels: Vec<UsedLabel>,
    events: Vec<FoldEvent>,
    expected: Option<ExpectedClosest>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
struct ExpectedClosest {
    label: String,
    key: String,
    reason: String,
    #[serde(default)]
    flips_direction: bool,
}

#[derive(Debug, Deserialize)]
struct InverseCase {
    name: String,
    label: String,
    expected: Option<String>,
}

#[derive(Debug, Deserialize)]
struct KeyCase {
    name: String,
    input: String,
    expected: String,
}

#[derive(Debug, Deserialize)]
struct CatalogCase {
    name: String,
    #[serde(default)]
    warns: bool,
    notes: Vec<VectorNote>,
    expected: Vec<ExpectedRecord>,
}

#[derive(Debug, Deserialize)]
struct VectorNote {
    path: String,
    body: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct ExpectedRecord {
    key: String,
    name: String,
    count: u64,
    spellings: Vec<ExpectedSpelling>,
    inverse: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct ExpectedSpelling {
    name: String,
    count: u64,
}

#[derive(Debug, Deserialize)]
struct FoldCase {
    name: String,
    events: Vec<FoldEvent>,
    expected_hidden: Vec<String>,
    expected_names: BTreeMap<String, String>,
    #[serde(default)]
    expected_descriptions: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct FoldEvent {
    path: String,
    line: u32,
    body: String,
}

#[derive(Debug, Deserialize)]
struct RankCase {
    name: String,
    query: String,
    hidden: String,
    labels: Vec<RankFixture>,
    expected: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RankFixture {
    name: String,
    count: u64,
    hidden: bool,
}

fn load_vectors() -> Vectors {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/relation_labels/vectors.json"
    ))
    .expect("relation label vectors parse")
}

#[test]
fn shared_vectors_cover_every_group() {
    let vectors = load_vectors();
    assert!(!vectors.key.is_empty());
    assert!(!vectors.catalog.is_empty());
    assert!(!vectors.fold.is_empty());
    assert!(!vectors.listing.is_empty());
    assert!(!vectors.standing.is_empty());
    assert!(!vectors.closest.is_empty());
    assert!(!vectors.rank.is_empty());
    assert!(!vectors.inverse.is_empty());
}

#[test]
fn vector_keys_match_the_one_key_function() {
    for case in &load_vectors().key {
        assert_eq!(
            relation_label_key(&case.input),
            case.expected,
            "key: {}",
            case.name
        );
    }
}

#[test]
fn vector_catalogs_scan_every_scope() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    for case in &load_vectors().catalog {
        let temp = tempfile::tempdir().expect("scratch vault");
        for note in &case.notes {
            let path = temp.path().join(&note.path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("note parent");
            }
            fs::write(&path, &note.body).expect("note body");
        }
        let catalog = Catalog::load(temp.path()).expect("catalog loads");
        let got: Vec<ExpectedRecord> = catalog
            .records()
            .map(|record| ExpectedRecord {
                key: record.key.clone(),
                name: record.name.clone(),
                count: record.count,
                spellings: record
                    .spellings
                    .iter()
                    .map(|spelling| ExpectedSpelling {
                        name: spelling.name.clone(),
                        count: spelling.count,
                    })
                    .collect(),
                inverse: record.inverse.clone(),
            })
            .collect();
        // Records iterate in key order; vectors list catalog order
        // (count desc, key, name). Re-sort the expectation the same way.
        let mut expected = case.expected.clone();
        expected.sort_by(|left, right| {
            right
                .count
                .cmp(&left.count)
                .then_with(|| left.key.cmp(&right.key))
                .then_with(|| left.name.cmp(&right.name))
        });
        let mut got = got;
        got.sort_by(|left, right| {
            right
                .count
                .cmp(&left.count)
                .then_with(|| left.key.cmp(&right.key))
                .then_with(|| left.name.cmp(&right.name))
        });
        assert_eq!(
            serde_json::to_value(&got).expect("got serializes"),
            serde_json::to_value(&expected).expect("expected serializes"),
            "catalog: {}",
            case.name
        );
        if case.warns {
            assert!(
                !catalog.warnings().is_empty(),
                "catalog: {} should warn",
                case.name
            );
        } else {
            assert!(
                catalog.warnings().is_empty(),
                "catalog: {} warnings: {:?}",
                case.name,
                catalog.warnings()
            );
        }
    }
}

/// Fold vector lines the way the reader does: malformed lines and foreign
/// kinds never reach the fold.
fn fold(events: &[FoldEvent]) -> Prefs {
    let parsed = events
        .iter()
        .filter_map(|event| {
            journal::parse_event(&event.body, &event.path, event.line)
        })
        .collect::<Vec<_>>();
    journal::fold_events(&parsed)
}

/// The catalog a vault with these link counts and journal lines would load.
fn vector_catalog(labels: &[UsedLabel], events: &[FoldEvent]) -> Catalog {
    let mut records = BTreeMap::new();
    let mut seen = Vec::new();
    for label in labels {
        for _ in 0..label.count {
            count_label(&mut records, &mut seen, &label.name);
        }
    }
    let mut catalog = Catalog {
        records,
        prefs: fold(events),
        warnings: Vec::new(),
        missed_notes: false,
    };
    catalog.add_journal_only_keys();
    catalog
}

#[test]
fn vector_listings_show_used_hidden_and_described_labels() {
    for case in &load_vectors().listing {
        let catalog = vector_catalog(&case.labels, &case.events);
        let mut rows = catalog
            .records()
            .map(|record| ListedLabel {
                key: record.key.clone(),
                name: record.name.clone(),
                count: record.count,
                hidden: catalog.is_hidden(&record.key),
                description: catalog
                    .description(&record.key)
                    .map(str::to_string),
            })
            .collect::<Vec<_>>();
        rows.sort_by(|left, right| {
            right
                .count
                .cmp(&left.count)
                .then_with(|| left.key.cmp(&right.key))
        });
        assert_eq!(rows, case.expected, "listing: {}", case.name);
    }
}

#[test]
fn vector_standings_match_the_one_rule() {
    for case in &load_vectors().standing {
        let catalog = vector_catalog(&case.labels, &case.events);
        let policy = RelationsConfig {
            cancel_labels: case
                .effects
                .iter()
                .map(|name| CancelLabel {
                    key: relation_label_key(name),
                    name: name.clone(),
                    dependents: DependentsPolicy::Free,
                })
                .collect(),
            ..RelationsConfig::default()
        };
        let key = relation_label_key(&case.label);
        let got = match catalog.standing(&key, &policy) {
            Standing::Fixed => "fixed",
            Standing::Described => "described",
            Standing::Known => "known",
            Standing::New => "new",
        };
        assert_eq!(got, case.expected, "standing: {}", case.name);
        assert_eq!(
            catalog.is_undescribed(&key, &policy),
            case.undescribed,
            "undescribed: {}",
            case.name
        );
    }
}

#[test]
fn standing_counts_links_only_when_nothing_cheaper_settles_the_label() {
    let prefs = fold(&[FoldEvent {
        path: "apollo.jsonl".to_string(),
        line: 1,
        body: "{\"v\":1,\"ts\":\"2026-12-23T10:01:00-05:00\",\"host\":\"apollo\",\"kind\":\"relation_label.describe\",\"key\":\"see\",\"name\":\"see\",\"description\":\"Worth a look.\"}".to_string(),
    }]);
    let unreadable = || Err::<bool, _>("the vault scan ran");
    assert_eq!(
        standing(&prefs, "see", false, unreadable),
        Ok(Standing::Described)
    );
    assert_eq!(
        standing(&prefs, "recurred from", false, unreadable),
        Ok(Standing::Fixed)
    );
    assert_eq!(
        standing(&prefs, "obsoleted by", true, unreadable),
        Ok(Standing::Known)
    );
    assert_eq!(
        standing(&prefs, "builds on", false, unreadable),
        Err("the vault scan ran")
    );
}

#[test]
fn vector_closest_labels_match() {
    for case in &load_vectors().closest {
        let catalog = vector_catalog(&case.labels, &case.events);
        let got = catalog.closest(&case.typed).map(|(record, reason)| {
            ExpectedClosest {
                label: record.name.clone(),
                key: record.key.clone(),
                reason: reason.as_str().to_string(),
                flips_direction: reason.flips_direction(),
            }
        });
        assert_eq!(got, case.expected, "closest: {}", case.name);
    }
}

#[test]
fn rename_events_serialize_reversed_only_when_set() {
    let rename = |reversed| {
        journal::serialize_event(
            journal::event_timestamp(),
            "apollo",
            &EventPayload::Rename {
                from: "a".to_string(),
                to: "b".to_string(),
                from_name: "a".to_string(),
                to_name: "b".to_string(),
                reversed,
            },
            "test",
        )
    };
    assert!(!rename(false).contains("reversed"));
    assert!(rename(true).contains("\"reversed\":true"));
}

#[test]
fn vector_folds_match_last_writer_wins() {
    for case in &load_vectors().fold {
        let prefs = fold(&case.events);
        let mut hidden: Vec<String> = prefs
            .names()
            .filter(|(key, _)| prefs.hidden(key))
            .map(|(key, _)| key.clone())
            .collect();
        hidden.sort();
        let mut expected_hidden = case.expected_hidden.clone();
        expected_hidden.sort();
        assert_eq!(hidden, expected_hidden, "fold: {}", case.name);
        let names: BTreeMap<String, String> = prefs
            .names()
            .map(|(key, name)| (key.clone(), name.clone()))
            .collect();
        assert_eq!(names, case.expected_names, "fold: {}", case.name);
        let descriptions: BTreeMap<String, String> = prefs
            .names()
            .filter_map(|(key, _)| {
                Some((key.clone(), prefs.description(key)?.to_string()))
            })
            .collect();
        assert_eq!(
            descriptions, case.expected_descriptions,
            "fold: {}",
            case.name
        );
    }
}

#[test]
fn vector_ranks_match_prefix_then_substring() {
    for case in &load_vectors().rank {
        let mut rows: BTreeMap<String, LabelRecord> = BTreeMap::new();
        let mut seen = Vec::new();
        for fixture in &case.labels {
            for _ in 0..fixture.count {
                count_label(&mut rows, &mut seen, &fixture.name);
            }
        }
        for record in rows.values_mut() {
            sort_spellings(record);
        }
        let mut events = Vec::new();
        for fixture in case.labels.iter().filter(|label| label.hidden) {
            let key = relation_label_key(&fixture.name);
            events.push(journal::JournalEvent {
                ts: journal::event_timestamp(),
                host: "test".to_string(),
                path: "test.jsonl".to_string(),
                line: 1,
                payload: EventPayload::Hide {
                    key,
                    name: fixture.name.clone(),
                },
            });
        }
        let prefs = journal::fold_events(&events);
        let catalog = Catalog {
            records: rows,
            prefs,
            warnings: Vec::new(),
            missed_notes: false,
        };
        let filter = match case.hidden.as_str() {
            "only" => HiddenFilter::Only,
            "include" => HiddenFilter::Include,
            _ => HiddenFilter::Exclude,
        };
        let got: Vec<String> = catalog
            .rank_for_query(&case.query, filter)
            .iter()
            .map(|record| record.name.clone())
            .collect();
        assert_eq!(got, case.expected, "rank: {}", case.name);
    }
}

#[test]
fn journal_append_round_trips_through_the_host_file() {
    let temp = tempfile::tempdir().expect("scratch vault");
    let vault = temp.path();
    let ts = journal::event_timestamp();
    let line = journal::append_event_at(
        vault,
        "apollo",
        &journal::EventPayload::Hide {
            key: "see".to_string(),
            name: "see".to_string(),
        },
        "test",
        ts,
    )
    .expect("append");
    assert!(line.contains("\"kind\":\"relation_label.hide\""));
    let path = journal::host_journal_path(vault, "apollo");
    assert!(path.is_file(), "host file: {}", path.display());
    let (events, warnings) = journal::read_journal(vault).expect("read back");
    assert!(warnings.is_empty());
    assert_eq!(events.len(), 1);
    let prefs = journal::fold_events(&events);
    assert!(prefs.hidden("see"));
}

#[test]
fn inverse_phrases_match_the_shared_vectors() {
    for case in &load_vectors().inverse {
        let got = inverse_phrase(&case.label);
        assert_eq!(
            got.as_deref(),
            case.expected.as_deref(),
            "inverse: {}",
            case.name
        );
        let upper = case.label.to_uppercase();
        assert_eq!(
            inverse_phrase(&upper).as_deref(),
            case.expected.as_deref(),
            "case-insensitive: {}",
            case.name
        );
    }
}

/// Enough notes that the fingerprint pass splits across worker threads.
#[test]
fn an_unread_note_is_read_again_until_it_can_be() {
    let vault = tempfile::tempdir().expect("vault");
    let cache = tempfile::tempdir().expect("cache");
    let _env = isolate_catalog_env(cache.path());
    let note = vault.path().join("a.md");
    let link = "- [ ] #task A ^a\n  - 🪢 **LINKS:** see [[b#^b]]\n";
    // Not text: the marker is there, the label is not readable.
    fs::write(&note, [link.as_bytes(), &[0xff]].concat()).expect("write note");
    let scan = || {
        scan::load_scan_of(vault.path(), vec![PathBuf::from("a.md")])
            .expect("scan")
    };
    for reads in 1..=2 {
        let found = scan();
        assert!(found.missed_notes);
        assert!(found.records.is_empty());
        assert_eq!(scan::test_note_scan_count(&note), reads);
    }
    // Inside its TTL, the snapshot still says so.
    assert!(scan::load_scan(vault.path()).expect("cached").missed_notes);

    fs::write(&note, link).expect("repair note");
    let found = scan();
    assert!(!found.missed_notes);
    assert_eq!(found.records["see"].count, 1);
    scan();
    assert_eq!(scan::test_note_scan_count(&note), 3);
}

#[test]
fn a_large_vault_keeps_each_note_with_its_own_facts() {
    let vault = tempfile::tempdir().expect("vault");
    let cache = tempfile::tempdir().expect("cache");
    let _env = isolate_catalog_env(cache.path());
    let note = |index: usize| vault.path().join(format!("n{index:04}.md"));
    let write = |index: usize, label: &str| {
        std::fs::write(
            note(index),
            format!("- [ ] #task T ^t\n  - 🪢 **LINKS:** {label} [[b#^b]]\n"),
        )
        .expect("write note");
    };
    for index in 0..1100 {
        write(index, if index % 2 == 0 { "see" } else { "extends" });
    }
    let counts = |note_paths: Option<Vec<std::path::PathBuf>>| {
        let scan = match note_paths {
            Some(note_paths) => scan::load_scan_of(vault.path(), note_paths),
            None => scan::load_scan(vault.path()),
        }
        .expect("scan");
        assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
        assert!(!scan.missed_notes);
        scan.records
            .into_iter()
            .map(|(key, record)| (key, record.count))
            .collect::<Vec<_>>()
    };
    let expect = |rows: &[(&str, u64)]| {
        rows.iter()
            .map(|(key, count)| (key.to_string(), *count))
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(None), expect(&[("extends", 550), ("see", 550)]));

    // One changed note near the end, one deleted near the start.
    let untouched = scan::test_note_scan_count(&note(500));
    write(1098, "replaces");
    std::fs::remove_file(note(3)).expect("delete note");
    scan::mark_stale(vault.path(), &[note(1098)]);
    let (walk, _) =
        crate::native::capture_dependency_tasks::vault_note_paths(vault.path());
    assert_eq!(
        counts(Some(walk)),
        expect(&[("extends", 549), ("replaces", 1), ("see", 549)])
    );
    assert_eq!(scan::test_note_scan_count(&note(500)), untouched);
}

#[test]
fn cold_empty_vault_persists_relation_cache() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let vault = tempfile::tempdir().expect("empty vault");
    let cache = scan::cache_path(vault.path());
    assert!(!cache.is_file(), "cold vault starts with no cache file");
    Catalog::load(vault.path()).expect("cold empty load");
    assert!(
        cache.is_file(),
        "a load with no existing cache file must persist even for a vault with zero notes"
    );
}

#[test]
fn catalog_scan_prunes_vanished_vaults_and_sweeps_orphan_files() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let live = tempfile::tempdir().expect("live vault");
    let vanished = tempfile::tempdir().expect("vanished vault");
    fs::write(
        live.path().join("tasks.md"),
        "- [ ] #task Live ^live\n  - 🪢 **LINKS:** see [[tasks#^live]]\n",
    )
    .expect("live note");

    // Prime the cache for the vault that is about to vanish, then
    // remove the vault directory itself.
    let vanished_cache = scan::cache_path(vanished.path());
    Catalog::load(vanished.path()).expect("prime vanished cache");
    assert!(vanished_cache.is_file(), "vanished cache is primed");

    let old_version = scan::relations_dir().join(format!(
        "catalog-v{}-{}.json",
        CACHE_VERSION - 1,
        "0".repeat(64)
    ));
    let unparseable = scan::relations_dir()
        .join(format!("catalog-v{CACHE_VERSION}-{}.json", "f".repeat(64)));
    let unrelated = scan::relations_dir().join("notes.txt");
    let stale_temp = scan::relations_dir().join(format!(
        ".catalog-v{CACHE_VERSION}-{}.json.123.tmp",
        "0".repeat(64)
    ));
    let fresh_temp = scan::relations_dir().join(format!(
        ".catalog-v{CACHE_VERSION}-{}.json.456.tmp",
        "0".repeat(64)
    ));
    let stale_old_temp = scan::relations_dir().join(format!(
        ".catalog-v{}-{}.json.789.tmp",
        CACHE_VERSION - 1,
        "0".repeat(64)
    ));
    let future_catalog = scan::relations_dir().join(format!(
        "catalog-v{}-{}.json",
        CACHE_VERSION + 1,
        "a".repeat(64)
    ));
    let future_temp = scan::relations_dir().join(format!(
        ".catalog-v{}-{}.json.999.tmp",
        CACHE_VERSION + 1,
        "a".repeat(64)
    ));
    let unrelated_tmp = scan::relations_dir().join("unrelated.tmp");
    let malformed_catalog = scan::relations_dir()
        .join(format!("catalog-v{CACHE_VERSION}-short.json"));
    let malformed_version_catalog = scan::relations_dir()
        .join(format!("catalog-vXYZ-{}.json", "0".repeat(64)));
    let malformed_temp_pid = scan::relations_dir().join(format!(
        ".catalog-v{CACHE_VERSION}-{}.json.abc.tmp",
        "0".repeat(64)
    ));
    let malformed_temp_hash = scan::relations_dir()
        .join(format!(".catalog-v{CACHE_VERSION}-short.json.123.tmp"));
    fs::write(&old_version, "stale version").unwrap();
    fs::write(&unparseable, "not json").unwrap();
    fs::write(&unrelated, "unrelated").unwrap();
    fs::write(&stale_temp, "stale write").unwrap();
    fs::write(&fresh_temp, "active write").unwrap();
    fs::write(&stale_old_temp, "stale older write").unwrap();
    fs::write(&future_catalog, "future version").unwrap();
    fs::write(&future_temp, "future write").unwrap();
    fs::write(&unrelated_tmp, "unrelated tmp").unwrap();
    fs::write(&malformed_catalog, "bad hash").unwrap();
    fs::write(&malformed_version_catalog, "bad version").unwrap();
    fs::write(&malformed_temp_pid, "bad pid").unwrap();
    fs::write(&malformed_temp_hash, "bad hash temp").unwrap();
    for aged in [
        &stale_temp,
        &stale_old_temp,
        &future_temp,
        &unrelated_tmp,
        &future_catalog,
        &malformed_catalog,
        &malformed_version_catalog,
        &malformed_temp_pid,
        &malformed_temp_hash,
    ] {
        fs::File::options()
            .write(true)
            .open(aged)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(
                SystemTime::now() - Duration::from_secs(10 * 60 + 1),
            ))
            .unwrap();
    }

    drop(vanished);

    let catalog = Catalog::load(live.path()).expect("live catalog loads");
    assert_eq!(catalog.known_count(), 1, "live scan finds its label");

    let live_cache = scan::cache_path(live.path());
    assert!(live_cache.is_file(), "live vault cache is kept");
    assert!(!vanished_cache.exists(), "vanished vault cache is removed");
    assert!(!old_version.exists(), "stale-version file is removed");
    assert!(!stale_temp.exists(), "stale atomic-write temp is removed");
    assert!(
        !stale_old_temp.exists(),
        "stale older-version atomic-write temp is removed"
    );
    assert!(fresh_temp.exists(), "fresh atomic-write temp is kept");
    assert!(
        unparseable.exists(),
        "unparseable current-version file is kept"
    );
    assert!(unrelated.exists(), "unrelated file is kept");
    assert!(unrelated_tmp.exists(), "aged unrelated tmp is preserved");
    assert!(
        future_catalog.exists(),
        "future-version catalog is preserved"
    );
    assert!(
        future_temp.exists(),
        "aged future-version atomic temp is preserved"
    );
    assert!(
        malformed_catalog.exists(),
        "malformed catalog name is preserved"
    );
    assert!(
        malformed_version_catalog.exists(),
        "non-numeric catalog version is preserved"
    );
    assert!(
        malformed_temp_pid.exists(),
        "non-numeric pid temp is preserved"
    );
    assert!(
        malformed_temp_hash.exists(),
        "malformed-hash temp is preserved"
    );
}
