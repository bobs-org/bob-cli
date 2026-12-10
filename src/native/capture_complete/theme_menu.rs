//! PT7 menu composition and PT8 lossless replacements.

use std::collections::BTreeSet;

use super::{
    model::PomodoroNameCandidate,
    pomodoros::{
        creation_candidate, pomodoro_name_candidates_from_entries,
        today_start_rows,
    },
};
use crate::native::{
    capture_language::selector_slug,
    capture_pomodoros::{
        canonicalize_pomodoro_name, select_named, NamedSelection, PomodoroScan,
        PomodoroState,
    },
    plan_budget::{normalize_component, split_components},
    pomodoro_themes::{
        preselect::MenuChoice, suggest::ThemeSuggestion, Catalog,
    },
};

pub(super) fn lossless_replacement(scan: &PomodoroScan, name: &str) -> String {
    let slug = selector_slug(name);
    let same_target = match select_named(scan, &slug) {
        NamedSelection::Missing { .. } => true,
        NamedSelection::Found(entry) | NamedSelection::CompletedOnly(entry) => {
            entry.name.as_deref().is_some_and(|selected| {
                normalize_component(selected) == normalize_component(name)
            })
        }
    };
    if same_target && canonicalize_pomodoro_name(&slug).as_deref() == Some(name)
    {
        slug
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Literal fields have already been decoded by the lexer. Their matching
/// uses keys, so a space never accidentally selects the hyphenated theme.
fn match_rank(name: &str, query: &str, literal: bool) -> Option<u8> {
    let (name, query) = if literal {
        (normalize_component(name), normalize_component(query))
    } else {
        (selector_slug(name), selector_slug(query))
    };
    if name == query && !query.is_empty() {
        Some(0)
    } else if name.starts_with(&query) {
        Some(1)
    } else if !literal && name.contains(&query) {
        Some(2)
    } else {
        None
    }
}

pub(super) fn compose(
    scan: &PomodoroScan,
    query: &str,
    catalog: Option<&Catalog>,
    start: bool,
    literal: bool,
    next_up_line: Option<usize>,
    accelerators: Option<&crate::native::config::TypeAcceleratorsConfig>,
) -> Vec<PomodoroNameCandidate> {
    let accelerator_key =
        catalog
            .zip(accelerators)
            .and_then(|(catalog, accelerators)| {
                active_accelerator_key(catalog, accelerators, query)
            });
    let today = if start {
        today_start_rows(scan, "", next_up_line)
    } else {
        pomodoro_name_candidates_from_entries(&scan.entries, "")
    };
    // Exclude components of *all* Today rows, before filtering the query.
    let exclusions: BTreeSet<String> = today
        .iter()
        .filter(|row| !row.requires_name)
        .filter_map(|row| row.name.as_deref())
        .flat_map(split_components)
        .map(|name| normalize_component(&name))
        .chain(
            catalog
                .into_iter()
                .flat_map(|catalog| catalog.hidden_keys().map(str::to_string)),
        )
        .collect();
    let exact_today = today.iter().any(|row| {
        !row.requires_name
            && row
                .name
                .as_deref()
                .is_some_and(|name| match_rank(name, query, literal) == Some(0))
    });
    let (utilities, mut matching): (Vec<_>, Vec<_>) =
        today.into_iter().partition(|row| {
            row.requires_name
                || (start
                    && row.time_range.is_some()
                    && row.state == PomodoroState::Open)
        });
    matching.retain(|row| {
        row.name
            .as_deref()
            .is_some_and(|name| match_rank(name, query, literal).is_some())
    });
    matching.sort_by_key(|row| {
        (
            start && row.state == PomodoroState::Completed,
            match_rank(row.name.as_deref().unwrap_or_default(), query, literal)
                .map(|rank| rank.max(1)),
        )
    });

    let mut prefix = Vec::new();
    let mut substring = Vec::new();
    if let Some(catalog) = catalog {
        let empty_cap = if catalog.has_configured() { 12 } else { 5 };
        let mut ranked = catalog.rank_for_menu(query, &exclusions);
        if let Some(accelerator_key) = accelerator_key.as_deref() {
            ranked.sort_by_key(|record| {
                normalize_component(&record.name) != accelerator_key
            });
        }
        for record in ranked
            .into_iter()
            .filter(|record| {
                let name_key = normalize_component(&record.name);
                match_rank(&record.name, query, literal).is_some()
                    || accelerator_key.as_deref() == Some(name_key.as_str())
            })
            .take(if query.is_empty() { empty_cap } else { 12 })
        {
            let mut row = creation_candidate(scan, record.name.clone());
            row.origin = Some("history");
            row.last_used = record.last_used.map(|date| date.to_string());
            row.days_used = record.days_used;
            let accelerator_match = accelerator_key.as_deref()
                == Some(normalize_component(&record.name).as_str());
            if match_rank(&record.name, query, literal) == Some(2)
                && !accelerator_match
            {
                substring.push(row);
            } else {
                prefix.push(row);
            }
        }
    }
    let exact_recent = prefix.iter().any(|row| {
        row.name
            .as_deref()
            .is_some_and(|name| match_rank(name, query, literal) == Some(0))
    });
    let can_place = scan.has_section
        && scan
            .entries
            .iter()
            .filter(|entry| {
                entry.state == PomodoroState::Open && entry.time_range.is_some()
            })
            .count()
            <= 1;
    let creation = (!exact_today && !exact_recent && can_place)
        .then(|| canonicalize_pomodoro_name(query))
        .flatten()
        .filter(|name| {
            catalog.is_none_or(|catalog| {
                !catalog.has_configured() || catalog.mintable_name(name)
            })
        })
        .map(|name| {
            let mut row = creation_candidate(scan, name.clone());
            if let Some(catalog) = catalog {
                row.hidden = catalog.is_hidden(&normalize_component(&name));
                row.similar_to = catalog.similar_to(&name);
            }
            row
        });
    let mut rows: Vec<_> = matching
        .into_iter()
        .chain(prefix)
        .chain(creation)
        .chain(substring)
        .chain(utilities)
        .collect();
    if let Some(catalog) = catalog.filter(|catalog| catalog.has_configured()) {
        rows.retain(|row| {
            if row.requires_name {
                return true;
            }
            let Some(name) = row.name.as_deref() else {
                return true;
            };
            if row.creates_pomodoro || row.origin == Some("history") {
                catalog.mintable_name(name)
            } else {
                true
            }
        });
    }
    for row in &mut rows {
        if let Some(name) = row.name.as_deref() {
            let selects_other = matches!(select_named(scan, &row.replacement),
                NamedSelection::Found(entry) | NamedSelection::CompletedOnly(entry)
                if entry.name.as_deref().is_some_and(|selected| normalize_component(selected) != normalize_component(name)));
            if (literal || selects_other) && !row.requires_name {
                row.replacement = lossless_replacement(scan, name);
            }
            if let Some(catalog) = catalog {
                row.themes = catalog.theme_refs_for_name(name);
            }
        }
    }
    rows
}

/// Apply the task-aware PT12 selection to the normal PT7-ranked menu.
/// Existing rows stay where PT7 put them. Only an empty-query create choice
/// is promoted to the top, and its Recent duplicate is removed.
pub(super) fn compose_task_aware(
    scan: &PomodoroScan,
    query: &str,
    catalog: Option<&Catalog>,
    start: bool,
    literal: bool,
    suggestion: &ThemeSuggestion,
    choice: MenuChoice,
    next_up_line: Option<usize>,
    accelerators: Option<&crate::native::config::TypeAcceleratorsConfig>,
) -> Vec<PomodoroNameCandidate> {
    let mut rows = compose(
        scan,
        query,
        catalog,
        start,
        literal,
        next_up_line,
        accelerators,
    );
    let selected_line = match choice {
        MenuChoice::Entry(index) => {
            scan.entries.get(index).map(|entry| entry.line)
        }
        MenuChoice::Create => None,
        MenuChoice::Fallback(_) => None,
    };
    if let Some(line) = selected_line {
        let selected_entry =
            scan.entries.iter().find(|entry| entry.line == line);
        let selected_key = selected_entry
            .and_then(|entry| entry.name.as_deref())
            .map(normalize_component);
        let selected_row = rows
            .iter()
            .position(|row| row.line == Some(line))
            .or_else(|| {
                rows.iter().position(|row| {
                    row.name.as_deref().is_some_and(|name| {
                        Some(normalize_component(name)) == selected_key
                    })
                })
            });
        if let Some(index) = selected_row {
            let row = &mut rows[index];
            if row.line != Some(line)
                && let Some(entry) = selected_entry
            {
                // Duplicate named entries collapse to one Today row. Keep
                // that row in place while directing acceptance to the
                // running (or first exact) occurrence selected by PT12.
                row.pomodoro_ref = Some(entry.pomodoro_ref.clone());
                row.line = Some(entry.line);
                row.state = entry.state;
                row.status_symbol = entry.status_symbol;
                row.time_range = entry.time_range.clone();
                row.placeholder = entry.placeholder;
                row.is_current = entry.is_current;
            }
            row.suggested = true;
            row.suggestion_label = Some(suggestion.label.clone());
        }
        return rows;
    }

    if !matches!(choice, MenuChoice::Create) {
        return rows;
    }

    let key = suggestion.theme.key.as_str();
    if !query.is_empty() {
        if let Some(row) = rows.iter_mut().find(|row| {
            row.name
                .as_deref()
                .is_some_and(|name| normalize_component(name) == key)
        }) {
            row.suggested = true;
            row.suggestion_label = Some(suggestion.label.clone());
        }
        return rows;
    }

    rows.retain(|row| {
        row.origin != Some("history")
            || !row
                .name
                .as_deref()
                .is_some_and(|name| normalize_component(name) == key)
    });
    if catalog.is_some_and(|catalog| {
        catalog.has_configured()
            && !catalog.mintable_name(&suggestion.theme.name)
    }) {
        return rows;
    }
    let mut create = creation_candidate(scan, suggestion.theme.name.clone());
    create.origin = Some("history");
    if let Some(record) = catalog.and_then(|catalog| catalog.get(key)) {
        create.last_used = Some(record.last_used.to_string());
        create.days_used = Some(record.days_used);
    }
    create.themes = catalog
        .map(|catalog| catalog.theme_refs_for_name(&suggestion.theme.name))
        .unwrap_or_default();
    create.suggested = true;
    create.suggestion_label = Some(suggestion.label.clone());
    rows.insert(0, create);
    rows
}

fn active_accelerator_key(
    catalog: &Catalog,
    accelerators: &crate::native::config::TypeAcceleratorsConfig,
    query: &str,
) -> Option<String> {
    if query.len() != 1 || !query.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let letter = query.as_bytes()[0].to_ascii_lowercase() as char;
    catalog
        .configured_themes()?
        .iter()
        .find(|theme| {
            !catalog.is_hidden(&theme.key)
                && accelerators
                    .accelerators
                    .get(&normalize_component(&theme.key))
                    .is_some_and(|accelerator| {
                        accelerator.letter == Some(letter)
                    })
        })
        .map(|theme| normalize_component(&theme.key))
}
