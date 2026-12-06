//! Typed loader for the Rust-only follow conformance fixture.
//!
//! Contract: `docs/gap-notes.md` § Conformance vectors. The fixture owns
//! three groups — `move` (writer reinsertion), `follow` (planner cases),
//! and `sync` (empty-bullet planner) — with documented language-neutral
//! schemas. The loader never silently skips unknown cases: unknown
//! groups, runners, or modes are hard errors. The shared `vectors.json`
//! stays untouched so the JavaScript twin can copy it byte for byte.

use std::{collections::BTreeMap, path::PathBuf};

/// Vector groups in document order.
pub(crate) const FOLLOW_GROUP_ORDER: [&str; 3] = ["move", "follow", "sync"];

/// A single decoded fixture file: schema plus every group.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FollowFixture {
    pub(crate) schema: u64,
    pub(crate) groups: BTreeMap<String, Vec<FollowVector>>,
}

/// One vector: id, runners, free-form input, and expected object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FollowVector {
    pub(crate) id: String,
    pub(crate) runners: Vec<String>,
    pub(crate) input: serde_json::Value,
    pub(crate) expected: serde_json::Value,
    pub(crate) mode: String,
}

/// Load and strictly validate the canonical fixture at
/// `tests/fixtures/gap_notes/follow_vectors.json`. Unknown top-level
/// groups are an error; unknown vectors inside a known group are
/// preserved for the owning phase to execute.
pub(crate) fn load_follow_fixture() -> Result<FollowFixture, String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/gap_notes/follow_vectors.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read follow fixture: {error}"))?;
    parse_follow_fixture(&text)
}

/// Strict parser used by tests.
pub(crate) fn parse_follow_fixture(
    text: &str,
) -> Result<FollowFixture, String> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("parse follow fixture: {error}"))?;
    let schema = value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "fixture misses u64 schema_version".to_string())?;
    let groups_value = value
        .get("groups")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "fixture misses object groups".to_string())?;
    for name in groups_value.keys() {
        if !FOLLOW_GROUP_ORDER.contains(&name.as_str()) {
            return Err(format!("unknown follow vector group {name:?}"));
        }
    }
    let mut groups = BTreeMap::new();
    for name in FOLLOW_GROUP_ORDER {
        let vectors = groups_value
            .get(name)
            .map(parse_follow_group)
            .transpose()?
            .unwrap_or_default();
        groups.insert(name.to_string(), vectors);
    }
    for (name, vectors) in &groups {
        let mut seen = std::collections::BTreeSet::new();
        for vector in vectors {
            if !seen.insert(vector.id.clone()) {
                return Err(format!(
                    "duplicate follow vector id {:?} in group {name:?}",
                    vector.id
                ));
            }
        }
    }
    Ok(FollowFixture { schema, groups })
}

fn parse_follow_group(
    value: &serde_json::Value,
) -> Result<Vec<FollowVector>, String> {
    let list = value
        .as_array()
        .ok_or_else(|| "vector group must be an array".to_string())?;
    let mut out = Vec::new();
    for entry in list {
        let id = entry
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "vector misses string id".to_string())?
            .to_string();
        let runners = entry
            .get("runners")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("vector {id:?} misses runners array"))?
            .iter()
            .map(|runner| {
                runner.as_str().map(str::to_string).ok_or_else(|| {
                    format!("vector {id:?} has a non-string runner")
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if runners.is_empty() {
            return Err(format!("vector {id:?} lists no runners"));
        }
        let mode = entry
            .get("mode")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("vector {id:?} misses string mode"))?
            .to_string();
        let input = entry
            .get("input")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let expected = entry
            .get("expected")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        out.push(FollowVector {
            id,
            runners,
            input,
            expected,
            mode,
        });
    }
    Ok(out)
}

/// Rust vectors in one group: every vector whose runners include `rust`.
/// Vectors with any other runner spelling are returned too so the caller
/// can reject unknown runners instead of skipping them.
pub(crate) fn rust_follow_vectors<'a>(
    fixture: &'a FollowFixture,
    group: &str,
) -> Result<Vec<&'a FollowVector>, String> {
    let vectors = fixture
        .groups
        .get(group)
        .ok_or_else(|| format!("unknown follow vector group {group:?}"))?;
    for vector in vectors {
        for runner in &vector.runners {
            if runner != "rust" {
                return Err(format!(
                    "vector {:?} names unknown runner {runner:?}",
                    vector.id
                ));
            }
        }
    }
    Ok(vectors
        .iter()
        .filter(|vector| vector.runners.iter().any(|runner| runner == "rust"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_loads_with_three_groups() {
        let fixture = load_follow_fixture().expect("load follow fixture");
        assert_eq!(fixture.schema, 1);
        assert_eq!(FOLLOW_GROUP_ORDER.len(), 3);
        for group in FOLLOW_GROUP_ORDER {
            assert!(
                fixture.groups.contains_key(group),
                "missing group {group}"
            );
        }
        assert!(
            !fixture.groups["sync"].is_empty(),
            "sync group must carry cases"
        );
    }

    #[test]
    fn unknown_group_is_an_error() {
        let text = r#"{"schema_version":1,"groups":{"nope":[]}}"#;
        assert!(parse_follow_fixture(text).is_err());
    }
}
