//! Primary-match order is a strict total order: the two reading-family
//! cycles the old per-pair comparator closed (bead `bob-cli-y8`), plus a
//! property test over random rows, families, and supersession.
use std::cmp::Ordering;
use std::path::Path;

use proptest::prelude::*;

use super::super::lineage::{apply_families, EarlierEntry, EarlierKind};
use super::super::row::{RefIdentity, RefRow};
use super::super::status::reading_state_rank;
use super::compare_primary;

const STATES: [&str; 5] =
    ["finished", "started", "queued", "dropped", "unknown"];

/// A row as `build_row` leaves it before `apply_families`: a family of one
/// keyed and ranked by itself.
fn row(path: &str, state: &str, superseded: bool, earlier: &[&str]) -> RefRow {
    RefRow {
        path: path.to_string(),
        link: format!("[[{}]]", path.strip_suffix(".md").unwrap_or(path)),
        title: "Bob SASE Delegation Design".to_string(),
        marker_id: None,
        origin: "external".to_string(),
        ref_type: Some("notes".to_string()),
        era: "modern".to_string(),
        status: None,
        status_sync: "ok".to_string(),
        frontmatter_status: None,
        legacy_status: None,
        blocked: false,
        blocked_by: Vec::new(),
        reading_state: state.to_string(),
        reading_state_source: "test".to_string(),
        parent: None,
        parent_chain: Vec::new(),
        task: None,
        book: None,
        urls: Vec::new(),
        earlier: earlier
            .iter()
            .map(|target| EarlierEntry {
                target: target.to_string(),
                label: None,
                kind: EarlierKind::Reading,
            })
            .collect(),
        reading: None,
        identity: RefIdentity {
            keys: Vec::new(),
            arxiv: None,
            doi: None,
        },
        agent: None,
        agent_url: None,
        author: None,
        published: None,
        video_format: None,
        captured: None,
        added: None,
        added_source: None,
        added_at: None,
        finished: None,
        finished_source: None,
        source_pdf: None,
        audio: None,
        annotation_count: 0,
        comment_count: 0,
        snapshot: None,
        research_ref: None,
        source_markdown: None,
        superseded_by: superseded
            .then(|| "ref/notes/replacement.md".to_string()),
        diagnostics: Vec::new(),
        family: path.to_string(),
        family_rank: reading_state_rank(state),
        has_later: false,
        id: None,
        source_block: None,
        source_path: None,
        source_id: None,
        source_blocks: Vec::new(),
        v2: false,
        task_line: None,
    }
}

/// Families resolve `Reading` entries against live rows only, so no vault
/// is needed on disk.
fn with_families(mut rows: Vec<RefRow>) -> Vec<RefRow> {
    apply_families(&mut rows, Path::new("/nonexistent-bob-vault"));
    rows
}

fn sorted_paths(mut rows: Vec<RefRow>) -> Vec<String> {
    rows.sort_by(compare_primary);
    rows.into_iter().map(|row| row.path).collect()
}

/// Every ordering of three rows.
fn permutations(rows: &[RefRow]) -> Vec<Vec<RefRow>> {
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    ORDERS
        .iter()
        .map(|order| order.iter().map(|index| rows[*index].clone()).collect())
        .collect()
}

#[test]
fn a_newer_dropped_reading_closes_no_cycle() {
    // The live-vault triple from bob-cli-y8; all three tied on title score.
    let a = "ref/chat/pypi_release_reliability_design_and_work_split.md";
    let b = "ref/notes/sase_blog_zettel_section_close_261209__v3.md";
    let c = "ref/notes/sase_blog_zettel_section_close_261209.md";
    let rows = with_families(vec![
        row(a, "queued", false, &[]),
        // v2 was deleted, so v3 keeps its number through a dangling entry.
        row(
            b,
            "dropped",
            false,
            &[
                "ref/notes/sase_blog_zettel_section_close_261209__v2",
                "ref/notes/sase_blog_zettel_section_close_261209",
            ],
        ),
        row(c, "finished", false, &[]),
    ]);
    assert_eq!(rows[1].reading, Some(3));
    assert_eq!(rows[2].reading, Some(1));
    assert_eq!(rows[1].family, c);
    assert_eq!(rows[2].family_rank, reading_state_rank("dropped"));

    assert_eq!(compare_primary(&rows[0], &rows[1]), Ordering::Less);
    assert_eq!(compare_primary(&rows[1], &rows[2]), Ordering::Less);
    assert_eq!(compare_primary(&rows[0], &rows[2]), Ordering::Less);
    for permutation in permutations(&rows) {
        assert_eq!(sorted_paths(permutation), [a, b, c]);
    }
}

#[test]
fn a_reread_sorts_as_one_block_at_its_newest_reading() {
    // v1 finished, v2 queued, and an unrelated started row between them:
    // the old comparator cycled v1 < X < v2 < v1.
    let v1 = "ref/papers/attention.md";
    let v2 = "ref/papers/attention__v2.md";
    let x = "ref/papers/unrelated.md";
    let rows = with_families(vec![
        row(v1, "finished", false, &[]),
        row(v2, "queued", false, &["ref/papers/attention"]),
        row(x, "started", false, &[]),
    ]);
    for permutation in permutations(&rows) {
        assert_eq!(sorted_paths(permutation), [x, v2, v1]);
    }
}

/// One random row: its reading state, whether it is superseded, and the
/// rows its `earlier:` list names. An index equal to the row's own
/// position stands for a dangling entry.
type RowSpec = (usize, bool, Vec<prop::sample::Index>);

fn rows_strategy() -> impl Strategy<Value = Vec<RefRow>> {
    prop::collection::vec(
        (
            0..STATES.len(),
            any::<bool>(),
            prop::collection::vec(any::<prop::sample::Index>(), 0..3),
        ),
        2..10,
    )
    .prop_flat_map(|specs: Vec<RowSpec>| {
        let order = (0..specs.len()).collect::<Vec<_>>();
        (Just(specs), Just(order).prop_shuffle())
    })
    .prop_map(|(specs, names)| {
        // Shuffled names keep path order independent of which rows can be
        // family roots (earlier rows only).
        let paths = names
            .iter()
            .map(|name| format!("ref/notes/n{name}.md"))
            .collect::<Vec<_>>();
        let rows = specs
            .iter()
            .enumerate()
            .map(|(position, (state, superseded, links))| {
                let mut targets = links
                    .iter()
                    .map(|link| link.index(position + 1))
                    .map(|target| {
                        if target == position {
                            format!("ref/notes/gone{position}")
                        } else {
                            paths[target].trim_end_matches(".md").to_string()
                        }
                    })
                    .collect::<Vec<_>>();
                targets.sort();
                targets.dedup();
                let targets =
                    targets.iter().map(String::as_str).collect::<Vec<_>>();
                row(&paths[position], STATES[*state], *superseded, &targets)
            })
            .collect();
        with_families(rows)
    })
}

fn is_family_of_one(index: usize, rows: &[RefRow]) -> bool {
    rows.iter()
        .enumerate()
        .all(|(other, row)| other == index || row.family != rows[index].family)
}

proptest! {
    #[test]
    fn primary_order_is_a_strict_total_order(rows in rows_strategy()) {
        let count = rows.len();
        for a in 0..count {
            for b in 0..count {
                let forward = compare_primary(&rows[a], &rows[b]);
                prop_assert_eq!(forward, compare_primary(&rows[b], &rows[a]).reverse());
                prop_assert_eq!(forward == Ordering::Equal, a == b);
                for c in 0..count {
                    if forward != Ordering::Greater
                        && compare_primary(&rows[b], &rows[c]) != Ordering::Greater
                    {
                        prop_assert_ne!(
                            compare_primary(&rows[a], &rows[c]),
                            Ordering::Greater,
                            "{} <= {} <= {}",
                            rows[a].path,
                            rows[b].path,
                            rows[c].path
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn primary_order_keeps_its_documented_rules(rows in rows_strategy()) {
        let count = rows.len();
        for a in 0..count {
            for b in 0..count {
                if a == b {
                    continue;
                }
                let (left, right) = (&rows[a], &rows[b]);
                let order = compare_primary(left, right);
                // Within one family, the newer reading leads.
                if left.family == right.family
                    && left.superseded_by.is_some() == right.superseded_by.is_some()
                    && let (Some(newer), Some(older)) = (left.reading, right.reading)
                    && newer > older
                {
                    prop_assert_eq!(order, Ordering::Less);
                }
                // Outside families, nothing changed: supersession, state, path.
                if is_family_of_one(a, &rows) && is_family_of_one(b, &rows) {
                    let expected = (
                        left.superseded_by.is_some(),
                        reading_state_rank(&left.reading_state),
                        &left.path,
                    )
                        .cmp(&(
                            right.superseded_by.is_some(),
                            reading_state_rank(&right.reading_state),
                            &right.path,
                        ));
                    prop_assert_eq!(order, expected);
                }
            }
        }
    }
}
