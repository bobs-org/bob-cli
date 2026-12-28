//! Fixture-driven REF group vectors RF1–RF14
//! (`tests/fixtures/freshness_ref/vectors.json`, the shared contract in
//! `docs/freshness.md` §10). bob-ledger-tools runs its byte-for-byte copy.

use serde_json::{json, Value};

use super::super::{
    state::{evaluate, FreshnessRow, Tier},
    vector_vault::{fixture, key, text, Case},
};

const FIXTURE: &str = "freshness_ref";

#[test]
fn ref_vectors_match_rust() {
    let fixture = fixture(FIXTURE);
    let vectors = fixture["cases"].as_array().expect("cases");
    assert_eq!(vectors.len(), 14);
    for vector in vectors {
        let id = text(&vector["id"]);
        let case = Case::new(&fixture["defaults"], vector);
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
            "ref_due": counts.ref_due,
            "due": counts.due,
            "new": counts.new,
            "resurfaced": counts.resurfaced,
            "rotten": counts.rotten,
            "walk": counts.walk,
            "decide": counts.decide,
        });
        assert_eq!(actual, json!(expected), "{id}: counts");
    }
}

/// REF regroups and never adds: without it every vector walks the same rows
/// with the same dates and answers, and each REF row is back in its base
/// group.
#[test]
fn turning_the_overlay_off_only_returns_rows_to_their_base_group() {
    let fixture = fixture(FIXTURE);
    let mut moved = 0;
    for vector in fixture["cases"].as_array().expect("cases") {
        let id = text(&vector["id"]);
        let case = Case::new(&fixture["defaults"], vector);
        let on = case.rows();
        let mut off = on.clone();
        off.iter_mut().for_each(|row| row.reading = false);

        let mut expected = case.counts(&on);
        for (with, without) in on.iter().zip(&off) {
            let today = case.snapshot.today;
            let with = evaluate(with, today, &case.snapshot.config);
            let mut without = evaluate(without, today, &case.snapshot.config);
            if with.tier == Some(Tier::Ref) {
                assert_eq!(without.tier, with.base_tier, "{id}");
                without.tier = with.tier;
                moved += 1;
                let (tiers, due) = match with.base_tier {
                    Some(Tier::New) => (&mut expected.by_tier.new, None),
                    Some(Tier::Pending) => (
                        &mut expected.by_tier.pending,
                        Some(&mut expected.pending_due),
                    ),
                    Some(Tier::Next) => (
                        &mut expected.by_tier.next,
                        Some(&mut expected.next_due),
                    ),
                    Some(Tier::Tickler) => {
                        (&mut expected.by_tier.tickler, None)
                    }
                    Some(Tier::Rotten) => (&mut expected.by_tier.rotten, None),
                    other => panic!("{id}: {other:?} never yields to REF"),
                };
                *tiers += 1;
                if let Some(due) = due {
                    *due += 1;
                }
            }
            assert_eq!(with, without, "{id}: only `tier` differs");
        }
        expected.by_tier.reading = 0;
        expected.ref_due = 0;
        assert_eq!(case.counts(&off), expected, "{id}: counts");

        let answers = |rows: &[FreshnessRow]| {
            let mut answers: Vec<_> = case
                .queue(rows)
                .iter()
                .map(|entry| {
                    let tier = entry.base_tier.as_str();
                    (key(entry), tier, entry.due_on, entry.decide)
                })
                .collect();
            answers.sort();
            answers
        };
        assert_eq!(answers(&on), answers(&off), "{id}: rows and answers");
    }
    assert!(moved > 40, "the vectors must move rows: {moved}");
}
