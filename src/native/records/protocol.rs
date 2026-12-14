//! Guarded JSON envelope for `bob records update -i`.
//!
//! This module parses the envelope once, following the
//! `bob albums update` protocol rules: duplicate keys anywhere refuse, and
//! unknown keys, versions, operations, fields, and wrong types are typed
//! refusals. It performs no vault I/O and never plans or writes. An empty
//! operation list is a valid no-op.
//!
//! Version 1 has two forms. `expect` guards the command's one record.
//! `expect_records` guards several records of one album by stem, and each
//! op may then name the record it edits.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value as JsonValue;

use super::super::albums::{
    prose_binding::ORDER_FIELD,
    update::protocol::check_duplicate_keys as check_duplicates,
};

pub(crate) const SCHEMA_VERSION: u32 = 1;

/// Structured envelope failure. Semantic refusals from planning (unknown
/// field, invalid value, required empty, stale record) reuse this shape so
/// the update command prints one typed error object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProtocolError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) op_index: Option<usize>,
    pub(crate) field: Option<String>,
    pub(crate) hint: Option<String>,
}

impl ProtocolError {
    pub(crate) fn envelope(
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: None,
            field: None,
            hint: None,
        }
    }

    pub(crate) fn op(
        code: &'static str,
        index: usize,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: Some(index),
            field: None,
            hint: None,
        }
    }

    pub(crate) fn op_hint(
        code: &'static str,
        index: usize,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: Some(index),
            field: None,
            hint: Some(hint.into()),
        }
    }

    fn field_hint(
        code: &'static str,
        index: usize,
        field: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: Some(index),
            field: Some(field.into()),
            hint: Some(hint.into()),
        }
    }
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.op_index {
            Some(index) => write!(
                formatter,
                "op {index} [{}]: {}",
                self.code, self.message
            ),
            None => {
                write!(formatter, "[{}]: {}", self.code, self.message)
            }
        }
    }
}

impl std::error::Error for ProtocolError {}

/// One parsed envelope, in the form its guard key selects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Request {
    Single(Envelope),
    Batch(BatchEnvelope),
}

/// Parsed envelope: the semantic fingerprint expectation plus ordered ops.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Envelope {
    pub(crate) expect: String,
    pub(crate) ops: Vec<Op>,
}

/// Parsed batch envelope. Stems are the caller's spelling; resolving them,
/// and refusing one field edited twice on one record, belongs to the
/// executor because two spellings can name the same note.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct BatchEnvelope {
    pub(crate) expect_records: BTreeMap<String, String>,
    pub(crate) ops: Vec<RecordOp>,
    pub(crate) restore: BTreeMap<String, Restoration>,
}

impl BatchEnvelope {
    /// The envelope behind `bob records reorder`, which moves the command's
    /// `STEM`.
    pub(crate) fn of_move(to: MoveTo) -> Self {
        Self {
            ops: vec![RecordOp {
                stem: None,
                op: Op::OrderMove { to },
            }],
            ..Self::default()
        }
    }
}

/// One batch op. `stem: None` targets the command's `STEM`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordOp {
    pub(crate) stem: Option<String>,
    pub(crate) op: Op,
}

/// Byte-exact undo for one record, written only by bob. When the note's
/// frontmatter still reads `expected`, the ops land as `prior`, which keeps
/// comments, quoting, and key order. It can never change a value the ops
/// do not name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Restoration {
    pub(crate) expected: String,
    pub(crate) prior: String,
}

/// The v1 operations. `field.set` carries the raw JSON value so the
/// caller converts it against the field schema (numbers stay numeric,
/// list members stay literal). `order.move` belongs to the batch form,
/// because making room can renumber the record's siblings.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Op {
    FieldSet { field: String, value: JsonValue },
    FieldUnset { field: String },
    OrderMove { to: MoveTo },
}

/// Where `order.move` puts a beat. Neighbours are the caller's stems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MoveTo {
    First,
    Last,
    Before(String),
    After(String),
}

impl MoveTo {
    pub(crate) fn neighbour(&self) -> Option<&str> {
        match self {
            Self::First | Self::Last => None,
            Self::Before(stem) | Self::After(stem) => Some(stem),
        }
    }
}

impl Op {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::FieldSet { .. } => "field.set",
            Self::FieldUnset { .. } => "field.unset",
            Self::OrderMove { .. } => "order.move",
        }
    }

    pub(crate) fn field(&self) -> &str {
        match self {
            Self::FieldSet { field, .. } | Self::FieldUnset { field } => field,
            Self::OrderMove { .. } => ORDER_FIELD,
        }
    }
}

/// Parse and strictly validate the JSON envelope.
pub(crate) fn parse_envelope(text: &str) -> Result<Request, ProtocolError> {
    // The shared duplicate-key scanner reports album-protocol codes; the
    // record envelope keeps its own `envelope_*` code family.
    if let Err(error) = check_duplicates(text) {
        return Err(ProtocolError::envelope(
            "envelope_duplicate_key",
            error.message,
        ));
    }
    let value: JsonValue = serde_json::from_str(text).map_err(|error| {
        ProtocolError::envelope(
            "envelope_malformed",
            format!("malformed JSON envelope: {error}"),
        )
    })?;
    let mapping = value.as_object().ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_wrong_type",
            "envelope must be a JSON object",
        )
    })?;
    const ALLOWED_TOP: &[&str] = &[
        "schema_version",
        "expect",
        "expect_records",
        "ops",
        "restore",
    ];
    for key in mapping.keys() {
        if !ALLOWED_TOP.contains(&key.as_str()) {
            return Err(ProtocolError::envelope(
                "envelope_unknown_key",
                format!(
                    "unknown envelope key {key:?}; expected one of {ALLOWED_TOP:?}"
                ),
            ));
        }
    }
    let version_value = mapping.get("schema_version").ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_missing_key",
            "envelope requires schema_version",
        )
    })?;
    let version = version_value.as_u64().ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_wrong_type",
            "schema_version must be an integer",
        )
    })?;
    if version != u64::from(SCHEMA_VERSION) {
        return Err(ProtocolError::envelope(
            "envelope_unknown_version",
            format!(
                "unsupported schema_version {version}; expected {}",
                SCHEMA_VERSION
            ),
        ));
    }
    if let Some(expect_records) = mapping.get("expect_records") {
        return parse_batch(mapping, expect_records).map(Request::Batch);
    }
    if mapping.contains_key("restore") {
        return Err(ProtocolError::envelope(
            "envelope_unknown_key",
            "restore is only valid beside expect_records",
        ));
    }
    let expect_value = mapping.get("expect").ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_missing_key",
            "envelope requires expect",
        )
    })?;
    let expect = parse_fingerprint(expect_value, "expect")?;
    let ops_array = ops_array(mapping)?;
    let mut ops = Vec::with_capacity(ops_array.len());
    let mut seen_fields = HashSet::new();
    for (index, raw) in ops_array.iter().enumerate() {
        let op = parse_op(raw, index, SINGLE_OP_KEYS)?;
        if !seen_fields.insert(op.field().to_owned()) {
            return Err(duplicate_field(index, op.field(), None));
        }
        ops.push(op);
    }
    Ok(Request::Single(Envelope { expect, ops }))
}

/// Parse the form that names its records: one fingerprint per stem, and an
/// optional `stem` on every op.
fn parse_batch(
    mapping: &serde_json::Map<String, JsonValue>,
    expect_records: &JsonValue,
) -> Result<BatchEnvelope, ProtocolError> {
    if mapping.contains_key("expect") {
        return Err(ProtocolError::envelope(
            "envelope_conflicting_expect",
            "envelope carries both expect and expect_records; use expect for one record or expect_records for several",
        ));
    }
    let records = expect_records.as_object().ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_wrong_type",
            "expect_records must map each stem to its fingerprint",
        )
    })?;
    let mut fingerprints = BTreeMap::new();
    for (stem, value) in records {
        let key = format!("expect_records.{stem}");
        fingerprints.insert(stem.clone(), parse_fingerprint(value, &key)?);
    }
    let ops = ops_array(mapping)?
        .iter()
        .enumerate()
        .map(|(index, raw)| {
            Ok(RecordOp {
                stem: optional_stem(raw, index)?,
                op: parse_op(raw, index, BATCH_OP_KEYS)?,
            })
        })
        .collect::<Result<Vec<_>, ProtocolError>>()?;
    let restore = match mapping.get("restore") {
        Some(value) => parse_restore(value)?,
        None => BTreeMap::new(),
    };
    Ok(BatchEnvelope {
        expect_records: fingerprints,
        ops,
        restore,
    })
}

fn parse_restore(
    value: &JsonValue,
) -> Result<BTreeMap<String, Restoration>, ProtocolError> {
    let records = value.as_object().ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_wrong_type",
            "restore must map each stem to its expected and prior frontmatter",
        )
    })?;
    records
        .iter()
        .map(|(stem, value)| {
            let wrong_shape = || {
                ProtocolError::envelope(
                    "envelope_wrong_type",
                    format!(
                        "restore.{stem} needs exactly the strings expected and prior"
                    ),
                )
            };
            let entry = value.as_object().ok_or_else(wrong_shape)?;
            match (entry.len(), entry.get("expected"), entry.get("prior")) {
                (
                    2,
                    Some(JsonValue::String(expected)),
                    Some(JsonValue::String(prior)),
                ) => Ok((
                    stem.clone(),
                    Restoration {
                        expected: expected.clone(),
                        prior: prior.clone(),
                    },
                )),
                _ => Err(wrong_shape()),
            }
        })
        .collect()
}

fn parse_fingerprint(
    value: &JsonValue,
    key: &str,
) -> Result<String, ProtocolError> {
    let text = value.as_str().ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_wrong_type",
            format!("{key} must be a string semantic fingerprint"),
        )
    })?;
    if text.trim().is_empty() {
        return Err(ProtocolError::envelope(
            "envelope_wrong_type",
            format!("{key} must be a non-empty fingerprint string"),
        ));
    }
    if !text.starts_with("sha256:") {
        return Err(ProtocolError::envelope(
            "envelope_wrong_type",
            format!("{key} must look like sha256:…"),
        ));
    }
    Ok(text.to_owned())
}

fn ops_array(
    mapping: &serde_json::Map<String, JsonValue>,
) -> Result<&Vec<JsonValue>, ProtocolError> {
    mapping
        .get("ops")
        .ok_or_else(|| {
            ProtocolError::envelope(
                "envelope_missing_key",
                "envelope requires ops",
            )
        })?
        .as_array()
        .ok_or_else(|| {
            ProtocolError::envelope(
                "envelope_wrong_type",
                "ops must be an array",
            )
        })
}

/// The at-most-once refusal. `stem` names the record in a batch.
pub(crate) fn duplicate_field(
    index: usize,
    field: &str,
    stem: Option<&str>,
) -> ProtocolError {
    let record = stem
        .map(|stem| format!(" for record `{stem}`"))
        .unwrap_or_default();
    ProtocolError::op(
        "envelope_duplicate_field",
        index,
        format!(
            "field {field:?} appears in more than one op{record}; each field may appear at most once"
        ),
    )
}

/// Keys every op shares in each form; an op adds its own after these.
const SINGLE_OP_KEYS: &[&str] = &["op"];
const BATCH_OP_KEYS: &[&str] = &["op", "stem"];

fn optional_stem(
    raw: &JsonValue,
    index: usize,
) -> Result<Option<String>, ProtocolError> {
    match raw.get("stem") {
        None => Ok(None),
        Some(JsonValue::String(stem)) if !stem.trim().is_empty() => {
            Ok(Some(stem.clone()))
        }
        Some(_) => Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "stem must be a non-empty string",
        )),
    }
}

/// Parse one op of the single form, as `inverse_ops` carries them.
pub(crate) fn parse_single_op(
    raw: &JsonValue,
    index: usize,
) -> Result<Op, ProtocolError> {
    parse_op(raw, index, SINGLE_OP_KEYS)
}

fn parse_op(
    raw: &JsonValue,
    index: usize,
    shared_keys: &[&str],
) -> Result<Op, ProtocolError> {
    let mapping = raw.as_object().ok_or_else(|| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            "each op must be a JSON object",
        )
    })?;
    let op_value = mapping.get("op").ok_or_else(|| {
        ProtocolError::op(
            "envelope_missing_key",
            index,
            "each op requires an op name",
        )
    })?;
    let op_name = op_value.as_str().ok_or_else(|| {
        ProtocolError::op("envelope_wrong_type", index, "op must be a string")
    })?;
    match op_name {
        "field.set" => parse_field_set(mapping, index, shared_keys),
        "field.unset" => parse_field_unset(mapping, index, shared_keys),
        "order.move" => parse_order_move(mapping, index, shared_keys),
        _ => Err(ProtocolError::op_hint(
            "envelope_unknown_op",
            index,
            format!("unknown op {op_name:?}"),
            "expected one of field.set, field.unset, order.move",
        )),
    }
}

fn parse_order_move(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
    shared_keys: &[&str],
) -> Result<Op, ProtocolError> {
    if !shared_keys.contains(&"stem") {
        return Err(ProtocolError::op_hint(
            "envelope_order_move_unguarded",
            index,
            "order.move can renumber several records, so it needs the form that guards several",
            "guard the envelope with expect_records instead of expect",
        ));
    }
    const PLACES: &[&str] = &["before", "after", "first", "last"];
    reject_unknown_op_keys(mapping, shared_keys, PLACES, index)?;
    let given = PLACES
        .iter()
        .filter_map(|key| Some((*key, mapping.get(*key)?)))
        .collect::<Vec<_>>();
    let [(key, value)] = given[..] else {
        return Err(ProtocolError::op(
            "envelope_order_move_place",
            index,
            format!(
                "order.move takes exactly one of before, after, first, and last; got {}",
                given.len()
            ),
        ));
    };
    let to = match (key, value) {
        ("before", JsonValue::String(stem)) if !stem.trim().is_empty() => {
            MoveTo::Before(stem.clone())
        }
        ("after", JsonValue::String(stem)) if !stem.trim().is_empty() => {
            MoveTo::After(stem.clone())
        }
        ("first", JsonValue::Bool(true)) => MoveTo::First,
        ("last", JsonValue::Bool(true)) => MoveTo::Last,
        _ => {
            let shape = match key {
                "before" | "after" => "a sibling's stem",
                _ => "true",
            };
            return Err(ProtocolError::op(
                "envelope_wrong_type",
                index,
                format!("{key} must be {shape}"),
            ));
        }
    };
    Ok(Op::OrderMove { to })
}

fn reject_unknown_op_keys(
    mapping: &serde_json::Map<String, JsonValue>,
    shared: &[&str],
    own: &[&str],
    index: usize,
) -> Result<(), ProtocolError> {
    let allowed = [shared, own].concat();
    for key in mapping.keys() {
        if !allowed.contains(&key.as_str()) {
            let mut error = ProtocolError::op(
                "envelope_unknown_key",
                index,
                format!(
                    "unknown key {key:?} for op {:?}; expected one of {allowed:?}",
                    mapping.get("op"),
                ),
            );
            if key == "stem" {
                error.hint = Some(
                    "an op names its record only in an envelope guarded by expect_records"
                        .to_owned(),
                );
            }
            return Err(error);
        }
    }
    Ok(())
}

fn required_field(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<String, ProtocolError> {
    let value = mapping.get("field").ok_or_else(|| {
        ProtocolError::op(
            "envelope_missing_key",
            index,
            "op requires \"field\"",
        )
    })?;
    let field = value.as_str().ok_or_else(|| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            "field must be a string",
        )
    })?;
    if field.trim().is_empty() {
        return Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "field must be a non-empty string",
        ));
    }
    Ok(field.to_owned())
}

fn parse_field_set(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
    shared_keys: &[&str],
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(mapping, shared_keys, &["field", "value"], index)?;
    let field = required_field(mapping, index)?;
    let value = mapping.get("value").ok_or_else(|| {
        ProtocolError::op(
            "envelope_missing_key",
            index,
            "field.set requires \"value\"",
        )
    })?;
    if let Some(text) = value.as_str()
        && text.is_empty()
    {
        return Err(ProtocolError::field_hint(
            "envelope_empty_value",
            index,
            field.clone(),
            format!(
                "field {field:?} has an empty string value; use field.unset to clear it"
            ),
            format!(
                "replace with {{\"op\":\"field.unset\",\"field\":{field:?}}}"
            ),
        ));
    }
    Ok(Op::FieldSet {
        field,
        value: value.clone(),
    })
}

fn parse_field_unset(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
    shared_keys: &[&str],
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(mapping, shared_keys, &["field"], index)?;
    let field = required_field(mapping, index)?;
    Ok(Op::FieldUnset { field })
}

/// Convert parsed ops into planner inputs against the record schema.
/// Values are typed JSON: strings for text, choice keys, dates, links, and
/// URLs; a number or numeric string for numbers; a string array for list
/// fields (numbers allowed inside for number lists). List members stay
/// literal and are never comma-split. Unknown fields become plain inputs so
/// planning refuses `record_unknown_field`; empty strings never reach here.
///
/// Each op arrives with its envelope index, so a batch that splits its ops
/// by record still reports the position the caller wrote. `order.move`
/// sets no value of its own: the batch settles it once every record is
/// planned.
pub(crate) fn ops_to_inputs<'a>(
    record_type: &super::schema::RecordType,
    ops: impl IntoIterator<Item = (usize, &'a Op)>,
) -> Result<Vec<super::schema::RecordFieldInput>, ProtocolError> {
    ops.into_iter()
        .filter_map(|(index, op)| match op {
            Op::FieldUnset { field } => {
                Some(Ok(super::schema::RecordFieldInput {
                    key: field.clone(),
                    state: super::schema::FieldInputState::SuppliedEmpty,
                    source_range: None,
                }))
            }
            Op::FieldSet { field, value } => {
                Some(value_state(record_type, field, value, index).map(
                    |state| super::schema::RecordFieldInput {
                        key: field.clone(),
                        state,
                        source_range: None,
                    },
                ))
            }
            Op::OrderMove { .. } => None,
        })
        .collect()
}

fn value_state(
    record_type: &super::schema::RecordType,
    field: &str,
    value: &JsonValue,
    index: usize,
) -> Result<super::schema::FieldInputState, ProtocolError> {
    use super::schema::FieldInputState;
    let Some(definition) = record_type.field(field) else {
        // Unknown fields refuse later as `record_unknown_field`; render
        // the JSON value plainly without splitting.
        let rendered = match value {
            JsonValue::String(text) => text.clone(),
            JsonValue::Array(_) => value.to_string(),
            _ => value.to_string(),
        };
        return Ok(FieldInputState::SuppliedValues(vec![rendered]));
    };
    if definition.list {
        let items = value.as_array().ok_or_else(|| {
            ProtocolError::op(
                "envelope_wrong_type",
                index,
                format!("list field {field:?} needs a string array"),
            )
        })?;
        let mut members = Vec::with_capacity(items.len());
        for item in items {
            match item {
                JsonValue::String(text) => members.push(text.clone()),
                JsonValue::Number(number)
                    if matches!(
                        definition.kind,
                        super::schema::FieldKind::Number
                    ) =>
                {
                    members.push(number.to_string());
                }
                _ => {
                    return Err(ProtocolError::op(
                        "envelope_wrong_type",
                        index,
                        format!("list field {field:?} needs a string array"),
                    ));
                }
            }
        }
        return Ok(FieldInputState::SuppliedLiteralValues(members));
    }
    match value {
        JsonValue::String(text) => {
            Ok(FieldInputState::SuppliedValues(vec![text.clone()]))
        }
        JsonValue::Number(number)
            if matches!(definition.kind, super::schema::FieldKind::Number) =>
        {
            Ok(FieldInputState::SuppliedValues(vec![number.to_string()]))
        }
        _ => Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            format!(
                "{} field {field:?} needs a {}",
                definition.kind.kind_name(),
                expected_json_shape(definition),
            ),
        )),
    }
}

fn expected_json_shape(
    definition: &super::schema::RecordField,
) -> &'static str {
    match definition.kind {
        super::schema::FieldKind::Number => "number or numeric string value",
        _ => "string value",
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_envelope, BatchEnvelope, Envelope, MoveTo, Op, Request};

    fn envelope(ops: &str) -> String {
        format!(
            "{{\"schema_version\":1,\"expect\":\"sha256:abc\",\"ops\":[{ops}]}}"
        )
    }

    fn single(text: &str) -> Envelope {
        match parse_envelope(text).expect("single envelope") {
            Request::Single(envelope) => envelope,
            Request::Batch(batch) => panic!("expected single: {batch:?}"),
        }
    }

    fn batch(text: &str) -> BatchEnvelope {
        match parse_envelope(text).expect("batch envelope") {
            Request::Batch(batch) => batch,
            Request::Single(envelope) => {
                panic!("expected batch: {envelope:?}")
            }
        }
    }

    fn refusal(text: &str) -> &'static str {
        parse_envelope(text).expect_err("refused envelope").code
    }

    #[test]
    fn empty_ops_is_a_valid_noop() {
        assert!(single(&envelope("")).ops.is_empty());
        let empty =
            batch(r#"{"schema_version":1,"expect_records":{},"ops":[]}"#);
        assert_eq!(empty, BatchEnvelope::default());
    }

    #[test]
    fn expect_records_selects_the_batch_form() {
        let parsed = batch(
            r#"{"schema_version":1,
                "expect_records":{"a":"sha256:1","b":"sha256:2"},
                "ops":[{"op":"field.set","stem":"a","field":"status","value":"cut"},
                       {"op":"field.unset","field":"status"}],
                "restore":{"a":{"expected":"x\n","prior":"y\n"}}}"#,
        );
        assert_eq!(parsed.expect_records["b"], "sha256:2");
        assert_eq!(parsed.ops[0].stem.as_deref(), Some("a"));
        assert_eq!(parsed.ops[1].stem, None);
        assert_eq!(parsed.restore["a"].prior, "y\n");
    }

    #[test]
    fn batch_shape_mistakes_refuse() {
        let with = |records: &str, rest: &str| {
            format!(
                "{{\"schema_version\":1,\"expect_records\":{records},{rest}}}"
            )
        };
        for (text, code) in [
            (with("[]", r#""ops":[]"#), "envelope_wrong_type"),
            (with(r#"{"a":7}"#, r#""ops":[]"#), "envelope_wrong_type"),
            (with(r#"{"a":"abc"}"#, r#""ops":[]"#), "envelope_wrong_type"),
            (
                with("{}", r#""expect":"sha256:1","ops":[]"#),
                "envelope_conflicting_expect",
            ),
            (with("{}", r#""restore":{}"#), "envelope_missing_key"),
            (
                with("{}", r#""ops":[],"restore":[]"#),
                "envelope_wrong_type",
            ),
            (
                with("{}", r#""ops":[],"restore":{"a":{"prior":"x"}}"#),
                "envelope_wrong_type",
            ),
            (
                with(
                    "{}",
                    r#""ops":[{"op":"field.unset","stem":"","field":"x"}]"#,
                ),
                "envelope_wrong_type",
            ),
            (
                with(
                    "{}",
                    r#""ops":[{"op":"field.unset","stem":3,"field":"x"}]"#,
                ),
                "envelope_wrong_type",
            ),
            (
                with(
                    "{}",
                    r#""ops":[{"op":"field.unset","field":"x","value":1}]"#,
                ),
                "envelope_unknown_key",
            ),
        ] {
            assert_eq!(refusal(&text), code, "{text}");
        }
        // The single form refuses both batch-only keys.
        let restore =
            r#"{"schema_version":1,"expect":"sha256:1","ops":[],"restore":{}}"#;
        assert_eq!(refusal(restore), "envelope_unknown_key");
        let error = parse_envelope(&envelope(
            r#"{"op":"field.unset","stem":"a","field":"x"}"#,
        ))
        .expect_err("stem without expect_records");
        assert_eq!(error.code, "envelope_unknown_key");
        assert!(error.hint.unwrap_or_default().contains("expect_records"));
    }

    #[test]
    fn order_move_names_exactly_one_place() {
        let moved = |place: &str| {
            format!(
                r#"{{"schema_version":1,"expect_records":{{}},
                    "ops":[{{"op":"order.move","stem":"a"{place}}}]}}"#
            )
        };
        for (place, expected) in [
            (r#","before":"b""#, MoveTo::Before("b".to_owned())),
            (r#","after":"b""#, MoveTo::After("b".to_owned())),
            (r#","first":true"#, MoveTo::First),
            (r#","last":true"#, MoveTo::Last),
        ] {
            let op = batch(&moved(place)).ops.remove(0).op;
            assert_eq!(op.name(), "order.move");
            assert_eq!(op.field(), "order");
            assert_eq!(op, Op::OrderMove { to: expected });
        }
        for (place, code) in [
            ("", "envelope_order_move_place"),
            (r#","first":true,"before":"b""#, "envelope_order_move_place"),
            (r#","before":"""#, "envelope_wrong_type"),
            (r#","after":3"#, "envelope_wrong_type"),
            (r#","last":false"#, "envelope_wrong_type"),
            (r#","last":true,"field":"order""#, "envelope_unknown_key"),
        ] {
            assert_eq!(refusal(&moved(place)), code, "{place}");
        }
        // One guarded record can't vouch for the siblings a move renumbers.
        let error =
            parse_envelope(&envelope(r#"{"op":"order.move","first":true}"#))
                .expect_err("single form");
        assert_eq!(error.code, "envelope_order_move_unguarded");
        assert!(error.hint.unwrap_or_default().contains("expect_records"));
    }

    #[test]
    fn duplicate_json_keys_refuse() {
        let text = "{\"schema_version\":1,\"expect\":\"sha256:abc\",\"ops\":[],\"ops\":[]}";
        let error = parse_envelope(text).expect_err("duplicate key");
        assert_eq!(error.code, "envelope_duplicate_key");
    }

    #[test]
    fn duplicate_fields_refuse() {
        let text = envelope(
            "{\"op\":\"field.set\",\"field\":\"status\",\"value\":\"liked\"},{\"op\":\"field.unset\",\"field\":\"status\"}",
        );
        let error = parse_envelope(&text).expect_err("duplicate field");
        assert_eq!(error.code, "envelope_duplicate_field");
    }

    #[test]
    fn unknown_op_version_and_keys_refuse() {
        let error =
            parse_envelope(&envelope("{\"op\":\"field.add\",\"field\":\"x\"}"))
                .expect_err("unknown op");
        assert_eq!(error.code, "envelope_unknown_op");
        let versioned =
            "{\"schema_version\":2,\"expect\":\"sha256:abc\",\"ops\":[]}";
        let error = parse_envelope(versioned).expect_err("unknown version");
        assert_eq!(error.code, "envelope_unknown_version");
        let keyed = "{\"schema_version\":1,\"expect\":\"sha256:abc\",\"ops\":[],\"extra\":1}";
        let error = parse_envelope(keyed).expect_err("unknown key");
        assert_eq!(error.code, "envelope_unknown_key");
    }

    #[test]
    fn empty_string_set_points_to_unset() {
        let text =
            envelope("{\"op\":\"field.set\",\"field\":\"url\",\"value\":\"\"}");
        let error = parse_envelope(&text).expect_err("empty string");
        assert_eq!(error.code, "envelope_empty_value");
        assert_eq!(error.field.as_deref(), Some("url"));
        assert!(error.hint.as_deref().unwrap_or("").contains("field.unset"));
    }

    #[test]
    fn unset_with_value_refuses() {
        let text = envelope(
            "{\"op\":\"field.unset\",\"field\":\"url\",\"value\":\"x\"}",
        );
        let error = parse_envelope(&text).expect_err("unset value");
        assert_eq!(error.code, "envelope_unknown_key");
    }
}
