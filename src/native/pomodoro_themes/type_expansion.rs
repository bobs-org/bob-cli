//! Pure configured-type prefix and accelerator rules shared by capture clients.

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

pub(crate) fn accelerator_target<'a>(
    configured: &'a [ConfiguredType],
    query: &str,
) -> Option<&'a ConfiguredType> {
    if query.len() != 1 || !query.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let letter = query.as_bytes()[0].to_ascii_lowercase() as char;
    configured.iter().find(|candidate| {
        !candidate.hidden && candidate.accelerator == Some(letter)
    })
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

fn name_has_prefix(name: &str, key: &str, query: &str) -> bool {
    let slug = selector_slug(query);
    let key_query = normalize_component(query);
    (!slug.is_empty() && selector_slug(name).starts_with(&slug))
        || (!key_query.is_empty()
            && normalize_component(key).starts_with(&key_query))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Vector {
        query: String,
        types: Vec<ConfiguredType>,
        expected: Option<String>,
    }

    #[derive(Deserialize)]
    struct Vectors {
        type_expansion: Vec<Vector>,
    }

    #[test]
    fn configured_type_expansion_vectors() {
        let vectors: Vectors = serde_json::from_str(include_str!(
            "../../../tests/fixtures/pomodoro_themes/vectors.json"
        ))
        .expect("type expansion vectors decode");
        for vector in vectors.type_expansion {
            let actual = accelerator_target(&vector.types, &vector.query)
                .or_else(|| unique_type(&vector.types, &vector.query))
                .map(|target| target.name.clone());
            assert_eq!(actual, vector.expected, "query {}", vector.query);
        }
    }
}
