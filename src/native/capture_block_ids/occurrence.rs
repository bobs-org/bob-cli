//! A recurring task's anchor names this occurrence, even when a mirror
//! needs the anchor before the task closes.

use std::{collections::HashSet, path::Path, sync::LazyLock};

use chrono::NaiveDate;
use regex::Regex;

use super::{
    is_valid_block_id, mint_block_id, suggest_ids_with_used,
    SUGGESTION_MAX_BYTES,
};
use crate::native::{
    block_links::same_block_id,
    collect_done::BlockIdReservations,
    dataview::{parse_details, TaskFormat},
    task_complete, task_fields,
};

static DATED_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(.+)-([0-9]{8})(?:-(?:[2-9]|[1-9][0-9]+))?$")
        .expect("dated block ID")
});

pub(crate) fn is_minted_occurrence_id(
    id: &str,
    occurrence_date: NaiveDate,
) -> bool {
    is_valid_block_id('^', id)
        && DATED_ID.captures(id).is_some_and(|parts| {
            parts[2] == occurrence_date.format("%Y%m%d").to_string()
        })
}

/// Carry an authored stem across runs, replacing the old date and any
/// collision counter. Recompute the word boundary as the counter grows.
/// The stem keeps its case, so a used ID counts in any case.
pub(crate) fn mint_occurrence_block_id(
    description: &str,
    existing_id: Option<&str>,
    occurrence_date: NaiveDate,
    used: &HashSet<&str>,
) -> String {
    let stem = match existing_id.filter(|id| is_valid_block_id('^', id)) {
        Some(id) => DATED_ID.replace(id, "$1").into_owned(),
        None => suggest_ids_with_used(description, '^', used)
            .into_iter()
            .next()
            .unwrap_or_else(|| "task".to_owned()),
    };
    let date = occurrence_date.format("%Y%m%d");
    for counter in 1usize.. {
        let suffix = if counter == 1 {
            format!("-{date}")
        } else {
            format!("-{date}-{counter}")
        };
        let limit = SUGGESTION_MAX_BYTES - suffix.len();
        let prefix = if stem.len() <= limit {
            &stem
        } else {
            // IDs are ASCII. A single overlong word has no safe cut.
            stem[..=limit]
                .rsplit_once('-')
                .map(|(head, _)| head)
                .filter(|head| !head.is_empty())
                .unwrap_or("task")
        };
        let candidate = format!("{prefix}{suffix}");
        if !used.iter().any(|taken| same_block_id(taken, &candidate)) {
            debug_assert!(super::is_minted_occurrence_id(
                &candidate,
                occurrence_date
            ));
            return candidate;
        }
    }
    unreachable!("suffixes are unbounded")
}

fn occurrence_date(line: &str) -> Option<NaiveDate> {
    let fields = task_fields::all_inline_fields(line);
    let emoji = if line.contains(['📅', '📆', '🗓', '⏳', '⌛', '🛫'])
    {
        let details = parse_details(line, TaskFormat::Emoji);
        [details.due, details.scheduled, details.start]
            .map(|field| field.and_then(|date| date.valid_date()))
    } else {
        [None; 3]
    };
    ["due", "scheduled", "start"]
        .into_iter()
        .zip(emoji)
        .find_map(|(key, fallback)| {
            fields
                .iter()
                .find(|field| field.key == key)
                .and_then(|field| {
                    task_fields::parse_strict_calendar_date(&field.value)
                })
                .or(fallback)
        })
}

/// Keep the exact original suggestion inputs for ordinary rows. A recurring
/// row without a reference date cannot safely acquire an occurrence ID.
pub(crate) fn mint_for_task_line(
    description: &str,
    line: &str,
    used: &HashSet<&str>,
    relative: &Path,
    contents: &str,
    reservations: &mut BlockIdReservations<'_>,
) -> Result<String, String> {
    let partner = reservations.partner_ids(relative, contents);
    let mut combined = used.clone();
    combined.extend(partner.iter().map(String::as_str));
    if !task_complete::is_recurring_task_line(line) {
        let id = mint_block_id(description, &combined);
        reservations.note_minted(relative, &id);
        return Ok(id);
    }
    let date = occurrence_date(line).ok_or_else(|| format!(
        "recurring_undated: cannot mint a block ID for {description:?} in {} without a due, scheduled, or start date",
        relative.display()
    ))?;
    let taken = reservations.for_note(relative, contents)?;
    combined.extend(taken.iter().map(String::as_str));
    // Some callers already supply a clean title, while others retain
    // Tasks metadata. Never take stem words from the recurrence rule.
    let title = if description.contains('🔁') {
        parse_details(description, TaskFormat::Emoji).description
    } else if description.contains("::") {
        parse_details(description, TaskFormat::Dataview).description
    } else {
        description.to_owned()
    };
    let id = super::mint_occurrence_block_id(&title, None, date, &combined);
    reservations.note_minted(relative, &id);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_occurrence_id_vectors() {
        let vectors: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/task_recur/id_vectors.json"
        ))
        .unwrap();
        assert_eq!(vectors["schema_version"], 1);
        for case in vectors["mint"].as_array().unwrap() {
            let date =
                case["occurrence_date"].as_str().unwrap().parse().unwrap();
            let used = case["used"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| id.as_str().unwrap())
                .collect();
            let id = mint_occurrence_block_id(
                case["description"].as_str().unwrap(),
                case["existing_id"].as_str(),
                date,
                &used,
            );
            assert_eq!(id, case["expected"], "{case}");
            assert!(id.len() <= SUGGESTION_MAX_BYTES);
            assert!(is_minted_occurrence_id(&id, date));
        }
        for case in vectors["is_minted"].as_array().unwrap() {
            let date =
                case["occurrence_date"].as_str().unwrap().parse().unwrap();
            assert_eq!(
                is_minted_occurrence_id(case["id"].as_str().unwrap(), date),
                case["expected"].as_bool().unwrap(),
                "{case}"
            );
        }
    }

    #[test]
    fn recurrence_rule_words_never_leak_into_the_stem() {
        for description in [
            "Call back 🔁 every day 📅 2026-12-21",
            "Call back (repeat:: every day) (start:: 2026-12-21)",
        ] {
            let line = format!("- [ ] #task {description}");
            let id = mint_for_task_line(
                description,
                &line,
                &HashSet::new(),
                Path::new("tasks.md"),
                &line,
                &mut BlockIdReservations::default(),
            )
            .unwrap();
            assert_eq!(id, "call-back-20261221");
        }
    }

    #[test]
    fn reference_date_prefers_due_then_scheduled_then_start() {
        for (fields, expected) in [
            ("[due:: 2026-01-04] [scheduled:: 2026-01-02] [start:: 2026-01-01]", "2026-01-04"),
            ("(start:: 2026-01-01) (scheduled:: 2026-01-02)", "2026-01-02"),
            ("[start:: 2026-01-01]", "2026-01-01"),
            ("🔁 every day 🛫 2026-01-01 ⏳️ 2026-01-02 📆 2026-01-04", "2026-01-04"),
        ] {
            assert_eq!(occurrence_date(fields), Some(expected.parse().unwrap()), "{fields}");
        }
        assert_eq!(
            occurrence_date("[created:: 2026-01-01] [due:: 2026-02-30]"),
            None
        );
    }
}
