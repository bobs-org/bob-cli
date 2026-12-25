//! Fixture-driven REVIEW group vectors IR1–IR16
//! (`tests/fixtures/freshness_in_review/vectors.json`, the shared contract in
//! `docs/freshness.md` §10). bob-ledger-tools runs its byte-for-byte copy.

use serde_json::{json, Value};

use super::{
    super::{
        state::{evaluate, FreshnessRow},
        vector_vault::{fixture, key, text, Case},
    },
    *,
};
use crate::native::env as bob_env;

const FIXTURE: &str = "freshness_in_review";

#[test]
fn in_review_vectors_match_rust() {
    let fixture = fixture(FIXTURE);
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
            let mut got = json!({
                "tier": entry.tier.as_str(),
                "decide": entry.decide,
            });
            if entry.base_tier != entry.tier {
                got["base_tier"] = json!(entry.base_tier.as_str());
            }
            if let Some(agent) = &entry.agent {
                got["agent"] = json!({
                    "note": agent.note(),
                    "name": agent.name,
                    "group": agent.group.as_str(),
                    "since": agent.since,
                });
                got["words"] = json!(words(agent, now).join(" · "));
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
            "in_review_due": counts.in_review_due,
            "pending_due": counts.pending_due,
            "walk": counts.walk,
            "due": counts.due,
            "decide": counts.decide,
        });
        assert_eq!(actual, json!(expected), "{id}: counts");
    }
}

/// REVIEW regroups and never adds: without its agents every vector walks the
/// same rows with the same answers, and only two tier counts change.
#[test]
fn turning_the_overlay_off_only_returns_rows_to_pending() {
    let fixture = fixture(FIXTURE);
    let mut moved = 0;
    for vector in fixture["cases"].as_array().expect("cases") {
        let id = text(&vector["id"]);
        let case = Case::new(&fixture["defaults"], vector);
        let on = case.rows();
        let mut off = on.clone();
        off.iter_mut().for_each(|row| row.agent = None);

        for (with, without) in on.iter().zip(&off) {
            let today = case.snapshot.today;
            let with = evaluate(with, today, &case.snapshot.config);
            let mut without = evaluate(without, today, &case.snapshot.config);
            assert_eq!(with.base_tier, without.base_tier, "{id}");
            moved += u32::from(with.tier != without.tier);
            without.tier = with.tier;
            without.agent = with.agent.clone();
            assert_eq!(with, without, "{id}: only `tier` and `agent` differ");
        }

        let answers = |rows: &[FreshnessRow]| {
            let mut keys: Vec<(String, bool)> = case
                .queue(rows)
                .iter()
                .map(|entry| (key(entry), entry.decide))
                .collect();
            keys.sort();
            keys
        };
        assert_eq!(answers(&on), answers(&off), "{id}: rows and decisions");

        let (with, mut without) = (case.counts(&on), case.counts(&off));
        assert_eq!(without.in_review_due, 0, "{id}");
        assert_eq!(
            without.pending_due,
            with.pending_due + with.in_review_due,
            "{id}: REVIEW plus PENDING is the old PENDING"
        );
        without.by_tier.pending = with.by_tier.pending;
        without.by_tier.in_review = with.by_tier.in_review;
        without.pending_due = with.pending_due;
        without.in_review_due = with.in_review_due;
        assert_eq!(with, without, "{id}: every other count");
    }
    assert!(moved > 20, "the vectors must move rows: {moved}");
}

#[test]
fn elapsed_time_reads_like_the_agent_chip() {
    let now = note_instant("2026-12-24T12:00:00Z").expect("instant");
    for (seconds, expected) in [
        (-301, None),
        (-300, Some("<1m")),
        (0, Some("<1m")),
        (59, Some("<1m")),
        (60, Some("1m")),
        (59 * 60 + 59, Some("59m")),
        (3600, Some("1h")),
        (2 * 3600 + 5 * 60, Some("2h 5m")),
        (24 * 3600 - 1, Some("23h 59m")),
        (24 * 3600, Some("1d")),
        (24 * 3600 + 59 * 60, Some("1d")),
        (3 * 24 * 3600 + 4 * 3600, Some("3d 4h")),
    ] {
        let then = now - chrono::Duration::seconds(seconds);
        assert_eq!(elapsed(then, now).as_deref(), expected, "{seconds}s");
    }
}
