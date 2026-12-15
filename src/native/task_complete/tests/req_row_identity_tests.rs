//! Req row identity: the close card, its writes, and carry key a req by one
//! semantic text (`task_reqs::req_key_text`). Every RQ case that pins
//! `row_keys` (stamped, plain, and duplicate-titled reqs) round-trips
//! close card → carry with one key and no `split_stale_ref`, while the
//! owner key still binds the exact owner-block preimage.

use std::path::{Path, PathBuf};

use chrono::NaiveDate;

use super::super::{
    req_close::{collect_owner, ReqCloseOwner},
    req_verdicts::{
        resolve_verdicts, revalidate_preimages, ReqVerdict, ReqVerdictRequest,
    },
    req_writes::plan_req_writes,
};
use crate::native::{
    note_tasks,
    task_move::VaultSnapshot,
    task_split::{carry, plan::SplitSettings},
};

fn task_settings() -> note_tasks::NoteTaskSettings {
    note_tasks::read_settings(Path::new("/no-bob-vault"))
}

fn split_settings() -> SplitSettings {
    SplitSettings {
        linked_from_lines: true,
        linked_from_mentions: true,
        inbox_route: "inbox.md".to_string(),
    }
}

/// The RQ cases that pin row keys, as `(id, note path, contents, case)`.
fn keyed_cases() -> Vec<(String, String, String, serde_json::Value)> {
    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/task_reqs/vectors.json"
    ))
    .expect("valid requirement vectors");
    let cases: Vec<_> = vectors["cases"]
        .as_array()
        .expect("case list")
        .iter()
        .filter(|case| case["expect"].get("row_keys").is_some())
        .map(|case| {
            let id = case["id"].as_str().expect("id").to_string();
            let owner_key =
                case["expect"]["owner_key"].as_str().expect("owner key");
            let note = owner_key
                .split_once('#')
                .map_or(owner_key, |(note, _)| note)
                .to_string();
            let mut contents = case["source_lines"]
                .as_array()
                .expect("source lines")
                .iter()
                .map(|line| line.as_str().expect("line"))
                .collect::<Vec<_>>()
                .join("\n");
            contents.push('\n');
            (id, note, contents, case.clone())
        })
        .collect();
    assert!(
        cases.len() >= 3,
        "stamped, plain, and duplicate-titled reqs pin row keys"
    );
    cases
}

/// The close-card owner for the note's first task.
fn card_owner(note: &str, contents: &str) -> ReqCloseOwner {
    let settings = task_settings();
    let scan = note_tasks::scan(contents, &settings);
    let task = scan.tasks().first().expect("owner task").clone();
    collect_owner(contents, Path::new(note), &task, &settings)
        .expect("non-recurring owner")
}

fn card_key(id: &str, owner: &ReqCloseOwner, line: usize) -> String {
    owner
        .nodes
        .iter()
        .find(|node| node.line == line)
        .unwrap_or_else(|| panic!("{id} card lists the req at line {line}"))
        .key
        .clone()
}

fn suffix(key: &str) -> &str {
    key.split_once("/req/").map_or(key, |(_, rest)| rest)
}

fn carry_selection(
    owner: &ReqCloseOwner,
    key: &str,
) -> super::super::req_verdicts::ReqVerdictSelection {
    resolve_verdicts(
        std::slice::from_ref(owner),
        &[],
        &[ReqVerdictRequest {
            selector: key.to_string(),
            verdict: ReqVerdict::Carry,
            reason: None,
        }],
        None,
    )
    .expect("carry verdict resolves")
}

#[test]
fn close_card_keys_match_the_shared_row_keys() {
    for (id, note, contents, case) in keyed_cases() {
        let owner = card_owner(&note, &contents);
        for row in case["expect"]["row_keys"].as_array().expect("row keys") {
            let line = row["line"].as_u64().expect("line") as usize;
            let expected = row["key"].as_str().expect("key");
            assert_eq!(
                suffix(&card_key(&id, &owner, line)),
                suffix(expected),
                "{id} card key at line {line}"
            );
        }
    }
}

#[test]
fn every_keyed_req_round_trips_close_card_to_carry() {
    let settings = task_settings();
    for (id, note, contents, case) in keyed_cases() {
        let owner = card_owner(&note, &contents);
        let snapshot = VaultSnapshot::from_notes([(
            PathBuf::from(&note),
            contents.clone(),
        )]);
        for row in case["expect"]["row_keys"].as_array().expect("row keys") {
            let line = row["line"].as_u64().expect("line") as usize;
            let key = card_key(&id, &owner, line);
            // The library carry resolves the card's key to this req.
            let outcome = carry::carry_req(
                &snapshot,
                Path::new(&note),
                owner.line,
                carry::ReqRef::RowKey(&key),
                "2026-12-15",
                None,
                &split_settings(),
                &settings,
            )
            .unwrap_or_else(|error| {
                panic!("{id} line {line} carries: {}", error.code)
            });
            assert!(!outcome.block_id.is_empty(), "{id} line {line}");
            // So does the card's own write pass, which re-finds the row by
            // its key and text before it carries.
            let selection = carry_selection(&owner, &key);
            let plan = plan_req_writes(
                &snapshot,
                std::slice::from_ref(&owner),
                &selection,
                "2026-12-15",
                None,
                NaiveDate::from_ymd_opt(2026, 12, 15).expect("date"),
                "2026-12-15 12:30",
                &split_settings(),
                &settings,
            )
            .unwrap_or_else(|error| {
                panic!("{id} line {line} card carry: {}", error.code())
            });
            assert_eq!(plan.outcomes.len(), 1, "{id} line {line}");
            assert_eq!(plan.outcomes[0].row_key, key, "{id} line {line}");
            assert!(plan.outcomes[0].carried.is_some(), "{id} line {line}");
        }
    }
}

#[test]
fn a_one_minute_owner_edit_still_refuses_as_stale() {
    for (id, note, contents, case) in keyed_cases() {
        let owner = card_owner(&note, &contents);
        let line = case["expect"]["row_keys"][0]["line"]
            .as_u64()
            .expect("line") as usize;
        let selection = carry_selection(&owner, &card_key(&id, &owner, line));
        let edited = contents.replacen(
            "[created_at:: 2026-12-15T12:12]",
            "[created_at:: 2026-12-15T12:13]",
            1,
        );
        assert_ne!(edited, contents, "{id} owner carries a birth minute");
        let fresh = card_owner(&note, &edited);
        assert_eq!(
            revalidate_preimages(&selection, &[fresh], &[])
                .expect_err("the owner-block preimage changed")
                .code(),
            "req_close_stale",
            "{id}"
        );
    }
}
