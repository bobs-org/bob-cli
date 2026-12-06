//! Typed loader for the shared gap-notes conformance fixture.
//!
//! Contract: `docs/gap-notes.md` § Conformance vectors. The fixture owns
//! four groups — `rows` (parse and diagnostics), `write` (pre-image,
//! operation, post-image, error), `join` (attachments, slices, covered
//! and outside notes), and `offer` (settled back-gap and late-close tail
//! rules) — with documented language-neutral schemas. The loader never
//! silently skips unknown cases: unknown groups, runners, or modes are
//! hard errors.

use std::{collections::BTreeMap, path::PathBuf};

/// Vector groups in document order.
pub(crate) const GROUP_ORDER: [&str; 4] = ["rows", "write", "join", "offer"];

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
    fn fixture_loads_with_four_groups() {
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
                            "empty" => GapRowKind::Empty,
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

    #[test]
    fn join_vectors_match_engine() {
        use super::super::join::{self, OutsideReason};
        use crate::native::day_span::adapter::adapt_contents;
        use crate::native::day_span::compute::{compute, DaySpanPolicy};
        use crate::native::gap_notes::parse::parse_all_sections;
        use chrono::NaiveDate;

        let fixture = load_fixture().expect("load gap-notes fixture");
        let vectors = rust_vectors(&fixture, "join").expect("join group");
        assert!(!vectors.is_empty(), "join group must carry cases");
        for vector in vectors {
            let id = vector.id.as_str();
            assert_eq!(vector.mode, "join", "{id}: join mode is join");
            let note = str_field(id, &vector.input, "note");
            let date = NaiveDate::parse_from_str(
                str_field(id, &vector.input, "date"),
                "%Y-%m-%d",
            )
            .unwrap_or_else(|_| panic!("{id}: date"));
            let now = pin_of(str_field(id, &vector.input, "now"));
            let is_today = vector.input["is_today"]
                .as_bool()
                .unwrap_or_else(|| panic!("{id}: is_today"));
            let threshold = match &vector.input["threshold"] {
                serde_json::Value::Null => 5,
                value => {
                    value.as_i64().unwrap_or_else(|| panic!("{id}: threshold"))
                }
            };
            let policy = if is_today {
                DaySpanPolicy::today(date, i64::from(now), None)
            } else {
                DaySpanPolicy::past(date)
            };
            let day = compute(&adapt_contents(note), &policy);
            let lines: Vec<&str> = note.lines().collect();
            let result = join::join_sections(
                &day,
                &parse_all_sections(&lines),
                threshold,
            );
            let expected = &vector.expected;
            assert_eq!(
                i64::from(result.noted),
                expected["noted"].as_i64().expect("{id}: noted"),
                "{id}: noted"
            );
            assert_eq!(
                i64::from(result.noteworthy),
                expected["noteworthy"].as_i64().expect("{id}: noteworthy"),
                "{id}: noteworthy"
            );
            assert_eq!(
                result.noted_minutes,
                expected["noted_minutes"]
                    .as_i64()
                    .expect("{id}: noted_minutes"),
                "{id}: noted_minutes"
            );
            let expected_attached = expected["attached"]
                .as_array()
                .expect("{id}: attached array");
            let actual_attached: Vec<&join::AttachedNote> = result
                .attached
                .iter()
                .flat_map(|(_, _, notes)| notes.iter())
                .chain(result.live.iter())
                .collect();
            assert_eq!(
                actual_attached.len(),
                expected_attached.len(),
                "{id}: attached count"
            );
            for (actual, expected_note) in
                actual_attached.iter().zip(expected_attached.iter())
            {
                assert_eq!(
                    format_colon(actual.at),
                    str_field(id, expected_note, "at"),
                    "{id}: attached at"
                );
                assert_eq!(
                    actual.text.as_str(),
                    str_field(id, expected_note, "text"),
                    "{id}: attached text"
                );
                assert_eq!(
                    actual.line as u64,
                    expected_note["line"].as_u64().expect("{id}: line"),
                    "{id}: attached line"
                );
                assert_eq!(
                    format_colon(actual.start),
                    str_field(id, expected_note, "start"),
                    "{id}: attached start"
                );
                assert_eq!(
                    format_colon(actual.end),
                    str_field(id, expected_note, "end"),
                    "{id}: attached end"
                );
                assert_eq!(
                    actual.minutes,
                    expected_note["minutes"].as_i64().expect("{id}: minutes"),
                    "{id}: attached minutes"
                );
            }
            let expected_covered =
                expected["covered"].as_array().expect("{id}: covered array");
            assert_eq!(
                result.covered.len(),
                expected_covered.len(),
                "{id}: covered count"
            );
            for (actual, expected_note) in
                result.covered.iter().zip(expected_covered.iter())
            {
                assert_eq!(
                    format_colon(actual.at),
                    str_field(id, expected_note, "at"),
                    "{id}: covered at"
                );
                let session = &expected_note["session"];
                assert_eq!(
                    format_colon(actual.session_start),
                    str_field(id, session, "start"),
                    "{id}: covered session start"
                );
            }
            let expected_outside =
                expected["outside"].as_array().expect("{id}: outside array");
            assert_eq!(
                result.outside.len(),
                expected_outside.len(),
                "{id}: outside count"
            );
            for (actual, expected_note) in
                result.outside.iter().zip(expected_outside.iter())
            {
                assert_eq!(
                    format_colon(actual.at),
                    str_field(id, expected_note, "at"),
                    "{id}: outside at"
                );
                let reason = str_field(id, expected_note, "reason");
                let expected_reason = match reason {
                    "before_span" => OutsideReason::BeforeSpan,
                    "after_span" => OutsideReason::AfterSpan,
                    "future" => OutsideReason::Future,
                    "no_span" => OutsideReason::NoSpan,
                    other => panic!("{id}: unknown reason {other:?}"),
                };
                assert_eq!(actual.reason, expected_reason, "{id}: reason");
            }
            let expected_empty =
                expected.get("empty").and_then(serde_json::Value::as_array);
            let empty_len = expected_empty.map_or(0, Vec::len);
            assert_eq!(result.empty.len(), empty_len, "{id}: empty count");
            if let Some(expected_empty) = expected_empty {
                for (actual, expected_bullet) in
                    result.empty.iter().zip(expected_empty.iter())
                {
                    assert_eq!(
                        format_colon(actual.at),
                        str_field(id, expected_bullet, "at"),
                        "{id}: empty at"
                    );
                    assert_eq!(
                        actual.line as u64,
                        expected_bullet["line"]
                            .as_u64()
                            .expect("{id}: empty line"),
                        "{id}: empty line"
                    );
                    assert_eq!(
                        format_colon(actual.start),
                        str_field(id, expected_bullet, "start"),
                        "{id}: empty start"
                    );
                    assert_eq!(
                        format_colon(actual.end),
                        str_field(id, expected_bullet, "end"),
                        "{id}: empty end"
                    );
                    assert_eq!(
                        actual.minutes,
                        expected_bullet["minutes"]
                            .as_i64()
                            .expect("{id}: empty minutes"),
                        "{id}: empty minutes"
                    );
                }
            }
            let expected_stale = expected
                .get("stale_empty")
                .and_then(serde_json::Value::as_array);
            let stale_len = expected_stale.map_or(0, Vec::len);
            assert_eq!(
                result.stale_empty.len(),
                stale_len,
                "{id}: stale_empty count"
            );
            if let Some(expected_stale) = expected_stale {
                for (actual, expected_bullet) in
                    result.stale_empty.iter().zip(expected_stale.iter())
                {
                    assert_eq!(
                        format_colon(actual.at),
                        str_field(id, expected_bullet, "at"),
                        "{id}: stale_empty at"
                    );
                    assert_eq!(
                        actual.reason.as_str(),
                        str_field(id, expected_bullet, "reason"),
                        "{id}: stale_empty reason"
                    );
                }
            }
        }
    }

    fn format_colon(minutes: i64) -> String {
        let minutes = minutes.clamp(0, 1440);
        if minutes == 1440 {
            return "24:00".to_string();
        }
        format!("{:02}:{:02}", minutes / 60, minutes % 60)
    }

    #[test]
    fn offer_vectors_match_engine() {
        use super::super::offer::{self, Gesture};
        use crate::native::day_span::adapter::adapt_contents;
        use crate::native::gap_notes::parse::parse_all_sections;
        use chrono::NaiveDate;

        let fixture = load_fixture().expect("load gap-notes fixture");
        let vectors = rust_vectors(&fixture, "offer").expect("offer group");
        assert!(!vectors.is_empty(), "offer group must carry cases");
        for vector in vectors {
            let id = vector.id.as_str();
            assert_eq!(vector.mode, "offer", "{id}: offer mode is offer");
            let note = str_field(id, &vector.input, "note");
            let date = NaiveDate::parse_from_str(
                str_field(id, &vector.input, "date"),
                "%Y-%m-%d",
            )
            .unwrap_or_else(|_| panic!("{id}: date"));
            let now = pin_of(str_field(id, &vector.input, "now"));
            let threshold = match &vector.input["threshold"] {
                serde_json::Value::Null => {
                    assert!(
                        vector.expected.is_null(),
                        "{id}: off never offers"
                    );
                    continue;
                }
                value => {
                    value.as_i64().unwrap_or_else(|| panic!("{id}: threshold"))
                }
            };
            let touched = vector.input["touched"]
                .as_array()
                .unwrap_or_else(|| panic!("{id}: touched array"))
                .iter()
                .map(|entry| {
                    let line = entry["line"]
                        .as_u64()
                        .unwrap_or_else(|| panic!("{id}: touched line"))
                        as usize;
                    let gesture = match str_field(id, entry, "gesture") {
                        "started" => Gesture::Started,
                        "tail_recorded" => Gesture::TailRecorded,
                        "closed" => Gesture::Closed,
                        other => panic!("{id}: unknown gesture {other:?}"),
                    };
                    (line, gesture)
                })
                .collect::<Vec<_>>();
            let lines: Vec<&str> = note.lines().collect();
            let notes = parse_all_sections(&lines)
                .into_iter()
                .flat_map(|section| section.rows)
                .collect::<Vec<_>>();
            let actual = offer::offer(
                &adapt_contents(note),
                &notes,
                date,
                i64::from(now),
                threshold,
                &touched,
            );
            match (actual, vector.expected.is_null()) {
                (None, true) => {}
                (Some(offer), false) => {
                    let value = serde_json::to_value(&offer)
                        .unwrap_or_else(|error| panic!("{id}: {error}"));
                    assert_eq!(value, vector.expected, "{id}: offer");
                }
                (Some(offer), true) => {
                    panic!("{id}: expected null, got {offer:?}")
                }
                (None, false) => {
                    panic!("{id}: expected an offer, got null")
                }
            }
        }
    }
}
