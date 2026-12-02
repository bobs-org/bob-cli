//! Typed loader for the shared gap-notes conformance fixture.
//!
//! Contract: `docs/gap-notes.md` § Conformance vectors. The fixture owns
//! two groups — `rows` (parse and diagnostics) and `write` (pre-image,
//! operation, post-image, error) — with documented language-neutral
//! schemas. The loader never silently skips unknown cases: unknown groups,
//! runners, or modes are hard errors.

use std::{collections::BTreeMap, path::PathBuf};

/// Both vector groups in document order.
pub(crate) const GROUP_ORDER: [&str; 2] = ["rows", "write"];

/// A single decoded fixture file: schema plus every group.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GapNotesFixture {
    pub(crate) schema: u64,
    pub(crate) groups: BTreeMap<String, Vec<GapNotesVector>>,
}

/// One vector: id, runners, free-form input, and expected object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GapNotesVector {
    pub(crate) id: String,
    pub(crate) runners: Vec<String>,
    pub(crate) input: serde_json::Value,
    pub(crate) expected: serde_json::Value,
    pub(crate) mode: String,
}

/// Load and strictly validate the canonical fixture at
/// `tests/fixtures/gap_notes/vectors.json`. Unknown top-level groups are
/// an error; unknown vectors inside a known group are preserved for the
/// owning phase to execute.
pub(crate) fn load_fixture() -> Result<GapNotesFixture, String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/gap_notes/vectors.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read gap-notes fixture: {error}"))?;
    parse_fixture(&text)
}

/// Strict parser used by tests and the JavaScript twin.
pub(crate) fn parse_fixture(text: &str) -> Result<GapNotesFixture, String> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("parse fixture: {error}"))?;
    let schema = value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "fixture misses u64 schema_version".to_string())?;
    let groups_value = value
        .get("groups")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "fixture misses object groups".to_string())?;
    for name in groups_value.keys() {
        if !GROUP_ORDER.contains(&name.as_str()) {
            return Err(format!("unknown gap-notes vector group {name:?}"));
        }
    }
    let mut groups = BTreeMap::new();
    for name in GROUP_ORDER {
        let vectors = groups_value
            .get(name)
            .map(parse_group)
            .transpose()?
            .unwrap_or_default();
        groups.insert(name.to_string(), vectors);
    }
    // Every vector id is unique within its group; duplicate ids hide
    // coverage gaps, so they are a fixture error.
    for (name, vectors) in &groups {
        let mut seen = std::collections::BTreeSet::new();
        for vector in vectors {
            if !seen.insert(vector.id.clone()) {
                return Err(format!(
                    "duplicate vector id {:?} in group {name:?}",
                    vector.id
                ));
            }
        }
    }
    Ok(GapNotesFixture { schema, groups })
}

fn parse_group(
    value: &serde_json::Value,
) -> Result<Vec<GapNotesVector>, String> {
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
        out.push(GapNotesVector {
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
pub(crate) fn rust_vectors<'a>(
    fixture: &'a GapNotesFixture,
    group: &str,
) -> Result<Vec<&'a GapNotesVector>, String> {
    let vectors = fixture
        .groups
        .get(group)
        .ok_or_else(|| format!("unknown gap-notes vector group {group:?}"))?;
    for vector in vectors {
        for runner in &vector.runners {
            if runner != "rust" && runner != "js" {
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

    fn str_field<'a>(
        id: &str,
        value: &'a serde_json::Value,
        field: &str,
    ) -> &'a str {
        value
            .get(field)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("{id}: expected string field {field:?}"))
    }

    fn pin_of(text: &str) -> u16 {
        let (left, right) = text.split_once(':').expect("HH:MM fixture pin");
        left.parse::<u16>().expect("hour") * 60
            + right.parse::<u16>().expect("minute")
    }

    #[test]
    fn fixture_loads_with_two_groups() {
        let fixture = load_fixture().expect("load gap-notes fixture");
        assert_eq!(fixture.schema, 1);
        for group in GROUP_ORDER {
            assert!(
                fixture.groups.contains_key(group),
                "missing group {group}"
            );
        }
    }

    #[test]
    fn unknown_group_is_an_error() {
        let text = r#"{"schema_version":1,"groups":{"nope":[]}}"#;
        assert!(parse_fixture(text).is_err());
    }

    #[test]
    fn unknown_runner_is_an_error() {
        let fixture = load_fixture().expect("load gap-notes fixture");
        for (group, vectors) in &fixture.groups {
            for vector in vectors {
                for runner in &vector.runners {
                    assert!(
                        runner == "rust" || runner == "js",
                        "group {group} vector {:?} names unknown runner {runner:?}",
                        vector.id
                    );
                }
            }
        }
    }

    #[test]
    fn rows_vectors_match_parser() {
        use super::super::parse::{self, GapRowKind};
        let fixture = load_fixture().expect("load gap-notes fixture");
        let vectors = rust_vectors(&fixture, "rows").expect("rows group");
        assert!(!vectors.is_empty(), "rows group must carry cases");
        for vector in vectors {
            let id = vector.id.as_str();
            assert_eq!(vector.mode, "parse", "{id}: rows mode is parse");
            let note = str_field(id, &vector.input, "note");
            let lines: Vec<&str> = note.lines().collect();
            let sections = parse::parse_all_sections(&lines);
            let expected = &vector.expected;
            match sections.as_slice() {
                [] => {
                    assert!(
                        expected
                            .get("header")
                            .is_some_and(serde_json::Value::is_null),
                        "{id}: expected a header"
                    );
                    assert!(
                        expected["rows"].as_array().is_some_and(Vec::is_empty),
                        "{id}: expected no rows"
                    );
                }
                [first, rest @ ..] => {
                    let header = expected
                        .get("header")
                        .and_then(serde_json::Value::as_u64)
                        .expect("{id}: header number")
                        as usize;
                    assert_eq!(first.header_number, header, "{id}: header");
                    let mut duplicates: Vec<usize> = expected["duplicates"]
                        .as_array()
                        .expect("{id}: duplicates array")
                        .iter()
                        .map(|value| {
                            value.as_u64().expect("{id}: duplicate line")
                                as usize
                        })
                        .collect();
                    duplicates.sort_unstable();
                    let mut actual: Vec<usize> =
                        parse::duplicate_gaps_headers(&lines)
                            .into_iter()
                            .filter(|line| *line != first.header_line)
                            .map(|line| line + 1)
                            .collect();
                    actual.sort_unstable();
                    assert_eq!(actual, duplicates, "{id}: duplicates");
                    let rows: Vec<&super::super::parse::GapNoteRow> =
                        std::iter::once(&first.rows)
                            .chain(rest.iter().map(|section| &section.rows))
                            .flatten()
                            .collect();
                    let expected_rows =
                        expected["rows"].as_array().expect("{id}: rows array");
                    assert_eq!(
                        rows.len(),
                        expected_rows.len(),
                        "{id}: row count"
                    );
                    for (row, expected_row) in
                        rows.iter().zip(expected_rows.iter())
                    {
                        let line = expected_row["line"]
                            .as_u64()
                            .expect("{id}: row line")
                            as usize;
                        assert_eq!(row.line, line, "{id}: row line");
                        let kind = str_field(id, expected_row, "kind");
                        let expected_kind = match kind {
                            "note" => GapRowKind::Note,
                            "malformed" => GapRowKind::Malformed,
                            other => panic!("{id}: unknown kind {other:?}"),
                        };
                        assert_eq!(row.kind, expected_kind, "{id}: kind");
                        assert_eq!(
                            row.hhmm.as_deref(),
                            expected_row["hhmm"].as_str(),
                            "{id}: hhmm"
                        );
                        assert_eq!(
                            row.text.as_deref(),
                            expected_row["text"].as_str(),
                            "{id}: text"
                        );
                        let children = expected_row["children"]
                            .as_u64()
                            .expect("{id}: children count")
                            as usize;
                        assert_eq!(
                            row.children_end - row.line_index - 1,
                            children,
                            "{id}: children"
                        );
                        assert_eq!(
                            row.malformed_reason,
                            expected_row["malformed_reason"]
                                .as_str()
                                .map(str::to_string)
                                .as_deref(),
                            "{id}: malformed reason"
                        );
                        assert_eq!(
                            row.duplicate_pin,
                            expected_row["duplicate_pin"]
                                .as_bool()
                                .unwrap_or(false),
                            "{id}: duplicate_pin"
                        );
                        assert_eq!(
                            row.too_long,
                            expected_row["too_long"].as_bool().unwrap_or(false),
                            "{id}: too_long"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn write_vectors_match_writer() {
        use super::super::write;
        let fixture = load_fixture().expect("load gap-notes fixture");
        let vectors = rust_vectors(&fixture, "write").expect("write group");
        assert!(!vectors.is_empty(), "write group must carry cases");
        for vector in vectors {
            let id = vector.id.as_str();
            assert_eq!(vector.mode, "apply", "{id}: write mode is apply");
            let note = str_field(id, &vector.input, "note");
            let pin = pin_of(str_field(id, &vector.input, "pin"));
            let op = str_field(id, &vector.input, "op");
            let expected = &vector.expected;
            let refusal = expected["refusal"].as_str();
            match op {
                "upsert" => {
                    let text = str_field(id, &vector.input, "text");
                    match write::upsert(note, pin, text) {
                        Ok(postimage) => {
                            assert!(
                                refusal.is_none(),
                                "{id}: expected refusal, got postimage"
                            );
                            assert_eq!(
                                postimage,
                                str_field(id, expected, "note"),
                                "{id}: postimage"
                            );
                        }
                        Err(refused) => {
                            assert_eq!(
                                refused.as_str(),
                                refusal.expect("{id}: refusal"),
                                "{id}: refusal"
                            );
                        }
                    }
                }
                "clear" => {
                    assert!(
                        refusal.is_none(),
                        "{id}: clear never refuses, got {refusal:?}"
                    );
                    assert_eq!(
                        write::clear(note, pin),
                        str_field(id, expected, "note"),
                        "{id}: postimage"
                    );
                }
                other => panic!("{id}: unknown op {other:?}"),
            }
        }
    }
}
