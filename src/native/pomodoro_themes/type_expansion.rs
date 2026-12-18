//! Pure configured-type prefix and accelerator rules shared by capture clients.

use std::collections::{BTreeMap, BTreeSet};

use crate::native::{
    capture_language::selector_slug, plan_budget::normalize_component,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct ConfiguredType {
    pub(crate) name: String,
    pub(crate) key: String,
    pub(crate) hidden: bool,
    pub(crate) accelerator: Option<char>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
#[allow(dead_code)]
pub(crate) enum TypeExpansionKind {
    Claimed,
    Prefix,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[allow(dead_code)]
pub(crate) struct TypeExpansion {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) kind: TypeExpansionKind,
    pub(crate) accelerator: Option<String>,
}

fn sanitize_accelerator(
    name: &str,
    hidden: bool,
    raw: Option<char>,
) -> Option<char> {
    if hidden {
        return None;
    }
    let letter = raw?.to_ascii_lowercase();
    if !letter.is_ascii_alphabetic() {
        return None;
    }
    if !selector_slug(name).to_ascii_lowercase().contains(letter) {
        return None;
    }
    if crate::native::clock_tags::is_reserved_prefix(&letter.to_string()) {
        return None;
    }
    Some(letter)
}

/// Normalize keys, drop empty names/keys, dedupe by normalized key (first
/// wins), clear hidden/invalid/absent-from-slug/reserved-clock claims, and
/// fail closed on conflicting active claims across types.
pub(crate) fn sanitize_configured_types(
    entries: &[ConfiguredType],
) -> Vec<ConfiguredType> {
    let mut out: Vec<ConfiguredType> = Vec::new();
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    for raw in entries {
        if raw.name.trim().is_empty() {
            continue;
        }
        let key_source = if raw.key.trim().is_empty() {
            &raw.name
        } else {
            &raw.key
        };
        let key = normalize_component(key_source);
        if key.is_empty() || !seen_keys.insert(key.clone()) {
            continue;
        }
        let accelerator =
            sanitize_accelerator(&raw.name, raw.hidden, raw.accelerator);
        out.push(ConfiguredType {
            name: raw.name.clone(),
            key,
            hidden: raw.hidden,
            accelerator,
        });
    }
    if out.is_empty() {
        return out;
    }
    let mut counts: BTreeMap<char, usize> = BTreeMap::new();
    for entry in &out {
        if !entry.hidden
            && let Some(letter) = entry.accelerator
        {
            *counts.entry(letter).or_default() += 1;
        }
    }
    for entry in &mut out {
        if let Some(letter) = entry.accelerator
            && counts.get(&letter).copied().unwrap_or(0) > 1
        {
            entry.accelerator = None;
        }
    }
    out
}

pub(crate) fn accelerator_target<'a>(
    configured: &'a [ConfiguredType],
    query: &str,
) -> Option<&'a ConfiguredType> {
    if query.len() != 1 || !query.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let letter = query.as_bytes()[0].to_ascii_lowercase() as char;
    let mut found: Option<&'a ConfiguredType> = None;
    for candidate in configured {
        if !candidate.hidden && candidate.accelerator == Some(letter) {
            if found.is_some() {
                return None;
            }
            found = Some(candidate);
        }
    }
    found
}

pub(crate) fn claimed_by_other(
    configured: &[ConfiguredType],
    target: &ConfiguredType,
    prefix: &str,
) -> bool {
    if prefix.len() != 1 || !prefix.as_bytes()[0].is_ascii_alphabetic() {
        return false;
    }
    let letter = prefix.as_bytes()[0].to_ascii_lowercase() as char;
    configured.iter().any(|candidate| {
        !candidate.hidden
            && candidate.key != target.key
            && candidate.accelerator == Some(letter)
    })
}

pub(crate) fn name_has_prefix(name: &str, key: &str, query: &str) -> bool {
    let slug = selector_slug(query);
    let key_query = normalize_component(query);
    (!slug.is_empty() && selector_slug(name).starts_with(&slug))
        || (!key_query.is_empty()
            && normalize_component(key).starts_with(&key_query))
}

pub(crate) fn unique_type<'a>(
    configured: &'a [ConfiguredType],
    query: &str,
) -> Option<&'a ConfiguredType> {
    if selector_slug(query).is_empty()
        || normalize_component(query).is_empty()
        || query.contains('+')
    {
        return None;
    }
    let mut matches = configured.iter().filter(|candidate| {
        name_has_prefix(&candidate.name, &candidate.key, query)
    });
    let target = matches.next()?;
    matches
        .next()
        .is_none()
        .then_some(target)
        .filter(|t| !t.hidden)
}

pub(crate) fn shortest_prefix(
    target: &ConfiguredType,
    configured: &[ConfiguredType],
    is_reserved: impl Fn(&str) -> bool,
    claimed_by_other: impl Fn(&ConfiguredType, &str) -> bool,
) -> Option<String> {
    let mut prefix = String::new();
    for character in selector_slug(&target.name).chars() {
        prefix.push(character);
        if unique_type(configured, &prefix).is_some_and(|u| u.key == target.key)
            && !is_reserved(&prefix)
            && !claimed_by_other(target, &prefix)
        {
            return Some(prefix);
        }
    }
    None
}

/// Active claimed letter if valid, else the shortest eligible prefix that
/// uniquely resolves to `target` under clock/agent and claimed-letter gates.
#[allow(dead_code)]
pub(crate) fn configured_type_accelerator(
    target: &ConfiguredType,
    configured: &[ConfiguredType],
) -> Option<String> {
    let sanitized = sanitize_configured_types(configured);
    let target_key = normalize_component(if target.key.trim().is_empty() {
        &target.name
    } else {
        &target.key
    });
    if target_key.is_empty() {
        return None;
    }
    let entry = sanitized
        .iter()
        .find(|candidate| candidate.key == target_key)?;
    if entry.hidden {
        return None;
    }
    if let Some(letter) = entry.accelerator {
        return Some(letter.to_string());
    }
    shortest_prefix(
        entry,
        &sanitized,
        |prefix| {
            crate::native::clock_tags::is_reserved_prefix(prefix)
                || crate::native::agent_tags::is_reserved_type_name(prefix)
        },
        |target, prefix| claimed_by_other(&sanitized, target, prefix),
    )
}

fn ascii_lower(value: &str) -> String {
    value.to_ascii_lowercase()
}

/// Pure task-type resolver mirroring the JS `pomodoroThemeResolveExpansion`:
/// at most one leading `#`, reject empty/composite/whitespace/quotes/
/// backslash, ASCII-fold, prefer a valid claimed letter, else unique slug/key
/// prefix with hidden competitors, clock-prefix and exact agent-tag guards.
#[allow(dead_code)]
pub(crate) fn resolve_task_type_expansion(
    configured: &[ConfiguredType],
    raw_query: &str,
) -> Option<TypeExpansion> {
    let sanitized = sanitize_configured_types(configured);
    if sanitized.is_empty() || raw_query.is_empty() {
        return None;
    }
    let stripped = raw_query.strip_prefix('#').unwrap_or(raw_query);
    if stripped.is_empty()
        || stripped.contains('+')
        || stripped.chars().any(|c| {
            c.is_whitespace() || c == '"' || c == '“' || c == '”' || c == '\\'
        })
    {
        return None;
    }
    let query = ascii_lower(stripped);
    if selector_slug(&query).is_empty()
        || normalize_component(&query).is_empty()
    {
        return None;
    }
    if query.len() == 1
        && query.as_bytes()[0].is_ascii_alphabetic()
        && query.chars().next().is_some_and(|c| c.is_ascii_lowercase())
    {
        if crate::native::clock_tags::is_reserved_prefix(&query)
            || crate::native::agent_tags::is_reserved_type_name(&query)
        {
            return None;
        }
        if let Some(claimed) = sanitized.iter().find(|candidate| {
            !candidate.hidden && candidate.accelerator == query.chars().next()
        }) {
            let letter = query.clone();
            return Some(TypeExpansion {
                key: claimed.key.clone(),
                name: claimed.name.clone(),
                kind: TypeExpansionKind::Claimed,
                accelerator: Some(letter),
            });
        }
    }
    if crate::native::clock_tags::is_reserved_prefix(&query)
        || crate::native::agent_tags::is_reserved_type_name(&query)
    {
        return None;
    }
    let target = unique_type(&sanitized, &query)?;
    if claimed_by_other(&sanitized, target, &query) {
        return None;
    }
    let accelerator = configured_type_accelerator(target, &sanitized);
    Some(TypeExpansion {
        key: target.key.clone(),
        name: target.name.clone(),
        kind: TypeExpansionKind::Prefix,
        accelerator,
    })
}

/// Character-offset display range mirroring Swift `completionAcceleratorRange`:
/// case-insensitive leading prefix, else first occurrence of a single letter.
#[allow(dead_code)]
pub(crate) fn accelerator_char_range(
    text: &str,
    accelerator: &str,
) -> Option<(usize, usize)> {
    if text.is_empty() || accelerator.is_empty() {
        return None;
    }
    let text_chars: Vec<char> = text.chars().collect();
    let acc_chars: Vec<char> = accelerator.chars().collect();
    if acc_chars.is_empty() || text_chars.len() < acc_chars.len() {
        return None;
    }
    fn eq_fold(left: char, right: char) -> bool {
        if left.eq_ignore_ascii_case(&right) {
            return true;
        }
        left.to_lowercase().next() == right.to_lowercase().next()
    }
    let mut prefix_matches = true;
    for (index, acc) in acc_chars.iter().enumerate() {
        if !eq_fold(text_chars[index], *acc) {
            prefix_matches = false;
            break;
        }
    }
    if prefix_matches {
        return Some((0, acc_chars.len()));
    }
    if acc_chars.len() == 1 {
        for (index, ch) in text_chars.iter().enumerate() {
            if eq_fold(*ch, acc_chars[0]) {
                return Some((index, index + 1));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct LegacyVector {
        query: String,
        types: Vec<RawEntry>,
        expected: Option<String>,
    }

    #[derive(Deserialize)]
    struct RawEntry {
        #[serde(default)]
        name: String,
        #[serde(default)]
        key: String,
        #[serde(default)]
        hidden: bool,
        #[serde(default)]
        accelerator: Option<String>,
    }

    #[derive(Deserialize)]
    struct ExpandVector {
        #[serde(default)]
        name: String,
        configured: Vec<RawEntry>,
        query: String,
        expected: Option<ExpectedExpansion>,
        #[serde(default)]
        accelerators:
            Option<std::collections::BTreeMap<String, Option<String>>>,
        #[serde(default)]
        ranges:
            Option<std::collections::BTreeMap<String, Option<(usize, usize)>>>,
        #[serde(default)]
        range_checks: Option<Vec<RangeCheck>>,
    }

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    struct ExpectedExpansion {
        key: String,
        name: String,
        kind: TypeExpansionKind,
        #[serde(default)]
        accelerator: Option<String>,
    }

    #[derive(Deserialize)]
    struct RangeCheck {
        text: String,
        accelerator: Option<String>,
        expected: Option<(usize, usize)>,
    }

    #[derive(Deserialize)]
    struct Vectors {
        #[serde(default)]
        type_expansion: Vec<LegacyVector>,
        #[serde(default)]
        type_expand: Vec<ExpandVector>,
    }

    fn to_configured(raw: &[RawEntry]) -> Vec<ConfiguredType> {
        raw.iter()
            .map(|entry| {
                let accelerator = entry.accelerator.as_deref().and_then(|s| {
                    if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() {
                        Some(s.as_bytes()[0].to_ascii_lowercase() as char)
                    } else {
                        None
                    }
                });
                ConfiguredType {
                    name: entry.name.clone(),
                    key: entry.key.clone(),
                    hidden: entry.hidden,
                    accelerator,
                }
            })
            .collect()
    }

    #[test]
    fn configured_type_expansion_vectors() {
        let vectors: Vectors = serde_json::from_str(include_str!(
            "../../../tests/fixtures/pomodoro_themes/vectors.json"
        ))
        .expect("type expansion vectors decode");
        for vector in &vectors.type_expansion {
            let configured = to_configured(&vector.types);
            let sanitized = sanitize_configured_types(&configured);
            let actual = accelerator_target(&sanitized, &vector.query)
                .or_else(|| unique_type(&sanitized, &vector.query))
                .map(|target| target.name.clone());
            assert_eq!(actual, vector.expected, "query {}", vector.query);
            // Shared production resolver agrees on the selected name.
            let resolved =
                resolve_task_type_expansion(&configured, &vector.query)
                    .map(|expansion| expansion.name);
            assert_eq!(resolved, vector.expected, "resolved {}", vector.query);
        }
        assert!(
            !vectors.type_expand.is_empty(),
            "type_expand suite must be nonempty"
        );
        for vector in &vectors.type_expand {
            let configured = to_configured(&vector.configured);
            let got = resolve_task_type_expansion(&configured, &vector.query);
            let expected = vector.expected.as_ref().map(|e| TypeExpansion {
                key: e.key.clone(),
                name: e.name.clone(),
                kind: e.kind,
                accelerator: e.accelerator.clone(),
            });
            assert_eq!(got, expected, "type_expand {}", vector.name);
            let sanitized = sanitize_configured_types(&configured);
            if let Some(wants) = vector.accelerators.as_ref() {
                for (key, expected_acc) in wants {
                    let target = ConfiguredType {
                        name: key.clone(),
                        key: key.clone(),
                        hidden: false,
                        accelerator: None,
                    };
                    let actual =
                        configured_type_accelerator(&target, &sanitized);
                    assert_eq!(
                        actual.as_ref(),
                        expected_acc.as_ref(),
                        "type_expand accelerator {}:{}",
                        vector.name,
                        key
                    );
                }
            }
            if let Some(wants) = vector.ranges.as_ref() {
                for (key, expected_range) in wants {
                    let entry = sanitized
                        .iter()
                        .find(|candidate| &candidate.key == key);
                    let acc = entry.and_then(|target| {
                        configured_type_accelerator(target, &sanitized)
                    });
                    let range = match (entry, acc.as_deref()) {
                        (Some(target), Some(acc)) => {
                            accelerator_char_range(&target.name, acc)
                        }
                        _ => None,
                    };
                    assert_eq!(
                        range, *expected_range,
                        "type_expand range {}:{}",
                        vector.name, key
                    );
                }
            }
            if let Some(checks) = vector.range_checks.as_ref() {
                for check in checks {
                    let range = match check.accelerator.as_deref() {
                        Some(acc) => accelerator_char_range(&check.text, acc),
                        None => None,
                    };
                    assert_eq!(
                        range, check.expected,
                        "type_expand range_check {}:{}",
                        vector.name, check.text
                    );
                }
            }
        }
    }

    #[test]
    fn accelerator_range_matches_completion_contract() {
        assert_eq!(accelerator_char_range("FIXUP", "fixu"), Some((0, 4)));
        assert_eq!(accelerator_char_range("CLEAN", "l"), Some((1, 2)));
        assert_eq!(accelerator_char_range("FIX", ""), None);
        assert_eq!(accelerator_char_range("", "b"), None);
    }
}
