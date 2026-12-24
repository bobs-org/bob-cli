//! Typed update envelope protocol for the guarded album schema writer.
//!
//! This module parses the JSON envelope once, rejects duplicate keys,
//! unknown versions/operations/keys, and wrong types with structured
//! diagnostics, and returns strongly typed operations for [`super::ops`].
//! It performs no vault I/O and never interpolates labels into shell
//! commands. An empty operation list is a valid no-op.

use std::collections::{HashMap, HashSet};

use serde_json::Value as JsonValue;

use crate::native::albums::WalkBySelection;

/// Operation names accepted by the album update envelope.
pub(crate) const ALBUM_UPDATE_OP_NAMES: &[&str] = &[
    "album.set",
    "walk_by.set",
    "prose.set",
    "field.add",
    "field.set",
    "field.move",
    "field.remove",
    "choice.add",
    "choice.set",
    "choice.move",
    "choice.remove",
];

pub(crate) const SCHEMA_VERSION: u32 = 1;

/// Structured protocol failure. Semantic refusals (used removals,
/// index references, storage clashes, prohibited rewrites) are reported
/// by `ops` with the same shape; this type covers malformed envelopes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProtocolError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) op_index: Option<usize>,
    pub(crate) hint: Option<String>,
}

impl ProtocolError {
    fn envelope(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: None,
            hint: None,
        }
    }

    fn op(
        code: &'static str,
        index: usize,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: Some(index),
            hint: None,
        }
    }

    fn op_hint(
        code: &'static str,
        index: usize,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            op_index: Some(index),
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

/// Parsed envelope: the semantic fingerprint expectation plus ordered ops.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Envelope {
    pub(crate) expect: String,
    pub(crate) ops: Vec<Op>,
    /// Optional server-produced byte restorations, aligned with `ops`.
    /// The operation layer ignores these; the span planner resolves each
    /// schema key path against the current note and checks its preimage.
    pub(crate) restorations: Vec<Option<Restoration>>,
}

/// Narrow byte restoration carried by an inverse operation. Paths are
/// schema key paths, never filesystem paths or client-supplied offsets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Restoration {
    pub(crate) spans: Vec<RestoreSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RestoreSpan {
    pub(crate) key_path: String,
    /// Exact current entry bytes, or `None` when the key is absent.
    pub(crate) expected: Option<String>,
    /// Exact prior entry bytes, or `None` when the key was absent.
    pub(crate) prior: Option<String>,
    /// Neighbor above the restored top-level slot. `None` omits the
    /// locator (legacy insert-at-close). `Some(None)` is JSON `null`
    /// (start of frontmatter). `Some(Some(key))` names that neighbor.
    /// Only valid for a top-level key.
    pub(crate) after: Option<Option<String>>,
    /// Neighbor below the restored top-level slot. `None` omits the
    /// locator. `Some(None)` is JSON `null` (frontmatter close).
    /// `Some(Some(key))` names that neighbor. Only valid for a top-level key.
    pub(crate) before: Option<Option<String>>,
}

/// Top-level album keys an operation edits beside `record:`.
pub(super) const TOP_LEVEL_KEYS: &[&str] = &["walk_by", "prose"];

/// The v1 operations. Positions are zero-based; `None` means append
/// for adds. `restore_key` / `restore_value` / `restore_values` are Undo-only
/// restoration metadata: they create absent keys, never rename existing keys.
/// `walk_by.set` carries `field: string|false|null`; `Absent` (`null`) unsets
/// the top-level `walk_by` key, `Disabled` (`false`) sets `walk_by: false`,
/// and `prose.set` unbinds the same way with a null `note`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Op {
    AlbumSet {
        set: HashMap<String, JsonValue>,
        unset: Vec<String>,
    },
    WalkBySet {
        field: WalkBySelection,
    },
    ProseSet {
        /// The note's link, or `None` to unbind.
        note: Option<String>,
        /// `None` keeps the current section field; `Some(None)` goes back
        /// to the default one.
        section_field: Option<Option<String>>,
        /// Section choice to heading. `None` keeps the current exceptions;
        /// empty clears them.
        sections: Option<Vec<(String, String)>>,
        /// Undo-only: contract entries (`role`, `status.to_write`) this op
        /// must leave absent. Unused ones are removed, and bob adds nothing.
        restore_absent: Option<Vec<String>>,
    },
    FieldAdd {
        label: String,
        kind: String,
        list: bool,
        suggest: bool,
        /// `None` means the wire key was omitted; `Some(None)` is an
        /// explicit undescribed field, which undo must preserve.
        description: Option<Option<String>>,
        position: Option<usize>,
        choices: Vec<ChoiceDraft>,
        always_sets: Option<Vec<String>>,
        restore_key: Option<String>,
        restore_values: Option<Vec<String>>,
    },
    FieldSet {
        field: String,
        set: HashMap<String, JsonValue>,
        unset: Vec<String>,
    },
    FieldMove {
        field: String,
        position: usize,
    },
    FieldRemove {
        field: String,
    },
    ChoiceAdd {
        field: String,
        label: String,
        emoji: Option<String>,
        /// `None` means the wire key was omitted; `Some(None)` is an
        /// explicit undescribed choice, which undo needs after additions
        /// become description-aware.
        description: Option<Option<String>>,
        rules: Option<JsonValue>,
        parent: Option<String>,
        position: Option<usize>,
        restore_value: Option<String>,
    },
    ChoiceSet {
        field: String,
        value: String,
        set: HashMap<String, JsonValue>,
    },
    ChoiceMove {
        field: String,
        value: String,
        position: usize,
    },
    ChoiceRemove {
        field: String,
        value: String,
    },
}

impl Op {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::AlbumSet { .. } => "album.set",
            Self::WalkBySet { .. } => "walk_by.set",
            Self::ProseSet { .. } => "prose.set",
            Self::FieldAdd { .. } => "field.add",
            Self::FieldSet { .. } => "field.set",
            Self::FieldMove { .. } => "field.move",
            Self::FieldRemove { .. } => "field.remove",
            Self::ChoiceAdd { .. } => "choice.add",
            Self::ChoiceSet { .. } => "choice.set",
            Self::ChoiceMove { .. } => "choice.move",
            Self::ChoiceRemove { .. } => "choice.remove",
        }
    }
}

/// One choice draft for `field.add` when `kind == "choices"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChoiceDraft {
    pub(crate) label: String,
    pub(crate) emoji: Option<String>,
    /// Preserve omitted versus explicit-null for inverse serialization.
    pub(crate) description: Option<Option<String>>,
    /// Optional outline parent; inverse restorations preserve it.
    pub(crate) parent: Option<String>,
    /// Rule metadata attached to the newly added choice, if any.
    pub(crate) rules: Option<JsonValue>,
}

/// Parse and strictly validate the JSON envelope.
pub(crate) fn parse_envelope(text: &str) -> Result<Envelope, ProtocolError> {
    check_duplicate_keys(text)?;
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
    const ALLOWED_TOP: &[&str] = &["schema_version", "expect", "ops"];
    for key in mapping.keys() {
        if !ALLOWED_TOP.contains(&key.as_str()) {
            return Err(ProtocolError::envelope(
                "envelope_unknown_key",
                format!("unknown envelope key {key:?}; expected one of {ALLOWED_TOP:?}"),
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
    let expect_value = mapping.get("expect").ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_missing_key",
            "envelope requires expect",
        )
    })?;
    let expect = expect_value.as_str().ok_or_else(|| {
        ProtocolError::envelope(
            "envelope_wrong_type",
            "expect must be a string semantic fingerprint",
        )
    })?;
    if expect.trim().is_empty() {
        return Err(ProtocolError::envelope(
            "envelope_wrong_type",
            "expect must be a non-empty fingerprint string",
        ));
    }
    if !expect.starts_with("sha256:") {
        return Err(ProtocolError::envelope(
            "envelope_wrong_type",
            "expect must look like sha256:…",
        ));
    }
    let ops_value = mapping.get("ops").ok_or_else(|| {
        ProtocolError::envelope("envelope_missing_key", "envelope requires ops")
    })?;
    let ops_array = ops_value.as_array().ok_or_else(|| {
        ProtocolError::envelope("envelope_wrong_type", "ops must be an array")
    })?;
    let mut ops = Vec::with_capacity(ops_array.len());
    let mut restorations = Vec::with_capacity(ops_array.len());
    for (index, raw) in ops_array.iter().enumerate() {
        ops.push(parse_op(raw, index)?);
        restorations.push(parse_restoration(raw, index)?);
    }
    Ok(Envelope {
        expect: expect.to_owned(),
        ops,
        restorations,
    })
}

fn parse_restoration(
    raw: &JsonValue,
    index: usize,
) -> Result<Option<Restoration>, ProtocolError> {
    let mapping = raw.as_object().ok_or_else(|| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            "each op must be a JSON object",
        )
    })?;
    let Some(value) = mapping.get("restore") else {
        return Ok(None);
    };
    let object = value.as_object().ok_or_else(|| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            "restore must be an object",
        )
    })?;
    for key in object.keys() {
        if key != "spans" {
            return Err(ProtocolError::op(
                "envelope_unknown_key",
                index,
                format!("unknown restore key {key:?}; expected \"spans\""),
            ));
        }
    }
    let entries = object.get("spans").ok_or_else(|| {
        ProtocolError::op(
            "envelope_missing_key",
            index,
            "restore requires spans",
        )
    })?;
    let entries = entries.as_array().ok_or_else(|| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            "restore.spans must be an array",
        )
    })?;
    if entries.is_empty() {
        return Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "restore.spans must not be empty",
        ));
    }
    let mut spans = Vec::with_capacity(entries.len());
    let mut paths = HashSet::new();
    for entry in entries {
        let fields = entry.as_object().ok_or_else(|| {
            ProtocolError::op(
                "envelope_wrong_type",
                index,
                "each restore span must be an object",
            )
        })?;
        for key in fields.keys() {
            if !["key_path", "expected", "prior", "after", "before"]
                .contains(&key.as_str())
            {
                return Err(ProtocolError::op(
                    "envelope_unknown_key",
                    index,
                    format!("unknown restore span key {key:?}"),
                ));
            }
        }
        let key_path = fields
            .get("key_path")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    "restore span key_path must be a string",
                )
            })?
            .to_owned();
        if !valid_restore_key_path(&key_path) {
            return Err(ProtocolError::op_hint(
                "envelope_wrong_type",
                index,
                format!("unsupported restore key_path {key_path:?}"),
                "restore paths must name walk_by, prose, or an album schema entry under record",
            ));
        }
        if !paths.insert(key_path.clone()) {
            return Err(ProtocolError::op(
                "envelope_duplicate_key",
                index,
                format!("restore contains duplicate key_path {key_path:?}"),
            ));
        }
        let expected = parse_optional_raw_span(fields, "expected", index)?;
        let prior = parse_optional_raw_span(fields, "prior", index)?;
        if !fields.contains_key("expected") || !fields.contains_key("prior") {
            return Err(ProtocolError::op(
                "envelope_missing_key",
                index,
                "restore spans require expected and prior (use null for an absent key)",
            ));
        }
        let after = parse_optional_locator(fields, "after", index)?;
        let before = parse_optional_locator(fields, "before", index)?;
        if (after.is_some() || before.is_some())
            && !TOP_LEVEL_KEYS.contains(&key_path.as_str())
        {
            return Err(ProtocolError::op_hint(
                "envelope_wrong_type",
                index,
                "restore locators are only valid for walk_by and prose",
                "after and before name the original slot of a top-level key",
            ));
        }
        spans.push(RestoreSpan {
            key_path,
            expected,
            prior,
            after,
            before,
        });
    }
    Ok(Some(Restoration { spans }))
}

fn parse_optional_locator(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
) -> Result<Option<Option<String>>, ProtocolError> {
    match mapping.get(key) {
        None => Ok(None),
        Some(JsonValue::Null) => Ok(Some(None)),
        Some(JsonValue::String(text)) => {
            if text.is_empty()
                || text.contains('.')
                || text.contains([' ', '\t', '\n', '\r'])
            {
                return Err(ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    format!(
                        "restore span {key} must be a top-level key or null"
                    ),
                ));
            }
            Ok(Some(Some(text.clone())))
        }
        Some(_) => Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            format!("restore span {key} must be a string or null"),
        )),
    }
}

fn parse_optional_raw_span(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
) -> Result<Option<String>, ProtocolError> {
    match mapping.get(key) {
        Some(JsonValue::String(text)) => Ok(Some(text.clone())),
        Some(JsonValue::Null) => Ok(None),
        Some(_) => Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            format!("restore span {key} must be a string or null"),
        )),
        None => Ok(None),
    }
}

fn valid_restore_key_path(path: &str) -> bool {
    if TOP_LEVEL_KEYS.contains(&path) {
        return true;
    }
    let parts = path.split('.').collect::<Vec<_>>();
    match parts.as_slice() {
        ["record"] => true,
        ["record", key] => {
            ["label", "plural", "dated_notes", "legacy", "fields"].contains(key)
        }
        ["record", "fields", field] => valid_schema_key(field),
        ["record", "fields", field, property] => {
            valid_schema_key(field)
                && [
                    "label",
                    "required",
                    "list",
                    "suggest",
                    "default",
                    "min",
                    "max",
                    "values",
                    "description",
                    "numbered",
                ]
                .contains(property)
        }
        ["record", "fields", field, "values", choice] => {
            valid_schema_key(field) && valid_schema_key(choice)
        }
        _ => false,
    }
}

fn valid_schema_key(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn parse_op(raw: &JsonValue, index: usize) -> Result<Op, ProtocolError> {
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
    if !ALBUM_UPDATE_OP_NAMES.contains(&op_name) {
        return Err(ProtocolError::op_hint(
            "envelope_unknown_op",
            index,
            format!("unknown op {op_name:?}"),
            "expected one of album.set, walk_by.set, prose.set, field.add, field.set, field.move, field.remove, choice.add, choice.set, choice.move, choice.remove",
        ));
    }
    match op_name {
        "album.set" => parse_album_set(mapping, index),
        "walk_by.set" => parse_walk_by_set(mapping, index),
        "prose.set" => parse_prose_set(mapping, index),
        "field.add" => parse_field_add(mapping, index),
        "field.set" => parse_field_set(mapping, index),
        "field.move" => parse_field_move(mapping, index),
        "field.remove" => parse_field_remove(mapping, index),
        "choice.add" => parse_choice_add(mapping, index),
        "choice.set" => parse_choice_set(mapping, index),
        "choice.move" => parse_choice_move(mapping, index),
        "choice.remove" => parse_choice_remove(mapping, index),
        _ => unreachable!("all accepted album update ops are matched above"),
    }
}

fn reject_unknown_op_keys(
    mapping: &serde_json::Map<String, JsonValue>,
    allowed: &[&str],
    index: usize,
) -> Result<(), ProtocolError> {
    for key in mapping.keys() {
        if key != "restore" && !allowed.contains(&key.as_str()) {
            return Err(ProtocolError::op(
                "envelope_unknown_key",
                index,
                format!(
                    "unknown key {key:?} for op {:?}; expected one of {allowed:?}",
                    mapping.get("op"),
                ),
            ));
        }
    }
    Ok(())
}

fn required_string(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
) -> Result<String, ProtocolError> {
    let value = mapping.get(key).ok_or_else(|| {
        ProtocolError::op(
            "envelope_missing_key",
            index,
            format!("op requires {key:?}"),
        )
    })?;
    value.as_str().map(str::to_owned).ok_or_else(|| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            format!("{key} must be a string"),
        )
    })
}

fn optional_string(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
) -> Result<Option<String>, ProtocolError> {
    match mapping.get(key) {
        None => Ok(None),
        Some(value) => {
            value.as_str().map(str::to_owned).map(Some).ok_or_else(|| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    format!("{key} must be a string"),
                )
            })
        }
    }
}

fn optional_bool(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
    default: bool,
) -> Result<bool, ProtocolError> {
    match mapping.get(key) {
        None => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| {
            ProtocolError::op(
                "envelope_wrong_type",
                index,
                format!("{key} must be a boolean"),
            )
        }),
    }
}

fn optional_position(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
) -> Result<Option<usize>, ProtocolError> {
    match mapping.get(key) {
        None => Ok(None),
        Some(value) => {
            let number = value.as_u64().ok_or_else(|| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    format!("{key} must be a non-negative integer position"),
                )
            })?;
            usize::try_from(number).map(Some).map_err(|_| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    format!("{key} position is too large"),
                )
            })
        }
    }
}

fn required_position(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
) -> Result<usize, ProtocolError> {
    let value = mapping.get(key).ok_or_else(|| {
        ProtocolError::op(
            "envelope_missing_key",
            index,
            format!("op requires {key:?}"),
        )
    })?;
    let number = value.as_u64().ok_or_else(|| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            format!("{key} must be a non-negative integer position"),
        )
    })?;
    usize::try_from(number).map_err(|_| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            format!("{key} position is too large"),
        )
    })
}

fn parse_set_map(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
) -> Result<HashMap<String, JsonValue>, ProtocolError> {
    match mapping.get(key) {
        None => Ok(HashMap::new()),
        Some(value) => {
            let object = value.as_object().ok_or_else(|| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    format!("{key} must be an object"),
                )
            })?;
            Ok(object
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect())
        }
    }
}

fn parse_unset_vec(
    mapping: &serde_json::Map<String, JsonValue>,
    key: &str,
    index: usize,
) -> Result<Vec<String>, ProtocolError> {
    match mapping.get(key) {
        None => Ok(Vec::new()),
        Some(value) => {
            let array = value.as_array().ok_or_else(|| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    format!("{key} must be an array of property names"),
                )
            })?;
            array
                .iter()
                .map(|item| {
                    item.as_str().map(str::to_owned).ok_or_else(|| {
                        ProtocolError::op(
                            "envelope_wrong_type",
                            index,
                            format!("{key} entries must be strings"),
                        )
                    })
                })
                .collect()
        }
    }
}

fn parse_album_set(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(mapping, &["op", "set", "unset"], index)?;
    let set = parse_set_map(mapping, "set", index)?;
    let unset = parse_unset_vec(mapping, "unset", index)?;
    if set.is_empty() && unset.is_empty() {
        return Err(ProtocolError::op(
            "envelope_missing_key",
            index,
            "album.set requires set and/or unset",
        ));
    }
    Ok(Op::AlbumSet { set, unset })
}

fn parse_walk_by_set(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(mapping, &["op", "field"], index)?;
    let raw = mapping.get("field").ok_or_else(|| {
        ProtocolError::op(
            "envelope_missing_key",
            index,
            "walk_by.set requires field (a field name, false, or null to unset)",
        )
    })?;
    match raw {
        JsonValue::Null => Ok(Op::WalkBySet {
            field: WalkBySelection::Absent,
        }),
        JsonValue::Bool(false) => Ok(Op::WalkBySet {
            field: WalkBySelection::Disabled,
        }),
        JsonValue::String(text) => Ok(Op::WalkBySet {
            field: WalkBySelection::Field(text.clone()),
        }),
        _ => Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "field must be a string, false, or null",
        )),
    }
}

fn parse_prose_set(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    let wrong_type = |message: &str| {
        ProtocolError::op("envelope_wrong_type", index, message)
    };
    reject_unknown_op_keys(
        mapping,
        &["op", "note", "section_field", "sections", "restore_absent"],
        index,
    )?;
    let note = match mapping.get("note") {
        None => {
            return Err(ProtocolError::op(
                "envelope_missing_key",
                index,
                "prose.set requires note (a link like \"[[your_post]]\", or null to unbind)",
            ));
        }
        Some(JsonValue::Null) => None,
        Some(JsonValue::String(text)) => Some(text.clone()),
        Some(_) => return Err(wrong_type("note must be a link or null")),
    };
    let section_field = match mapping.get("section_field") {
        None => None,
        Some(JsonValue::Null) => Some(None),
        Some(JsonValue::String(text)) => Some(Some(text.clone())),
        Some(_) => {
            return Err(wrong_type("section_field must be a string or null"));
        }
    };
    let sections = match mapping.get("sections") {
        None => None,
        Some(JsonValue::Null) => Some(Vec::new()),
        Some(JsonValue::Object(entries)) => Some(
            entries
                .iter()
                .map(|(choice, heading)| {
                    heading
                        .as_str()
                        .map(|heading| (choice.clone(), heading.to_owned()))
                        .ok_or_else(|| {
                            wrong_type(
                                "each sections value must be `preamble` or the words of one heading",
                            )
                        })
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(_) => return Err(wrong_type("sections must be an object or null")),
    };
    if note.is_none() && (section_field.is_some() || sections.is_some()) {
        return Err(wrong_type(
            "section_field and sections need a note; send only note: null to unbind",
        ));
    }
    let restore_absent = mapping
        .contains_key("restore_absent")
        .then(|| parse_unset_vec(mapping, "restore_absent", index))
        .transpose()?;
    Ok(Op::ProseSet {
        note,
        section_field,
        sections,
        restore_absent,
    })
}

fn parse_field_add(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(
        mapping,
        &[
            "op",
            "label",
            "kind",
            "list",
            "suggest",
            "description",
            "always_sets",
            "position",
            "choices",
            "restore_key",
            "restore_values",
        ],
        index,
    )?;
    let label = required_string(mapping, "label", index)?;
    let kind = optional_string(mapping, "kind", index)?
        .unwrap_or_else(|| "text".to_owned());
    const KINDS: &[&str] =
        &["text", "choices", "date", "link", "url", "number", "area"];
    // `root` parses so that the op can say why no album takes it.
    if !KINDS.contains(&kind.as_str()) && kind != "root" {
        return Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            format!("kind must be one of {KINDS:?}; got {kind:?}"),
        ));
    }
    let list = optional_bool(mapping, "list", index, false)?;
    let suggest = optional_bool(mapping, "suggest", index, false)?;
    let description = optional_description(mapping.get("description"), index)?;
    let always_sets = optional_string_array(
        mapping.get("always_sets"),
        "always_sets",
        index,
    )?
    .filter(|values| !values.is_empty());
    let position = optional_position(mapping, "position", index)?;
    let restore_key = optional_string(mapping, "restore_key", index)?;
    let restore_values = match mapping.get("restore_values") {
        None => None,
        Some(value) => {
            let array = value.as_array().ok_or_else(|| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    "restore_values must be an array of stored choice keys",
                )
            })?;
            let mut values = Vec::with_capacity(array.len());
            for entry in array {
                let text = entry.as_str().ok_or_else(|| {
                    ProtocolError::op(
                        "envelope_wrong_type",
                        index,
                        "each restore value must be a string",
                    )
                })?;
                values.push(text.to_owned());
            }
            Some(values)
        }
    };
    let choices = match mapping.get("choices") {
        None => Vec::new(),
        Some(value) => {
            let array = value.as_array().ok_or_else(|| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    "choices must be an array of label/emoji/description objects",
                )
            })?;
            let mut drafts = Vec::with_capacity(array.len());
            for entry in array {
                let entry_map = entry.as_object().ok_or_else(|| {
                    ProtocolError::op(
                        "envelope_wrong_type",
                        index,
                        "each choice must be an object",
                    )
                })?;
                for key in entry_map.keys() {
                    if !["label", "emoji", "parent", "description", "rules"]
                        .contains(&key.as_str())
                    {
                        return Err(ProtocolError::op(
                            "envelope_unknown_key",
                            index,
                            format!("unknown choice key {key:?}"),
                        ));
                    }
                }
                let label_value = entry_map.get("label").ok_or_else(|| {
                    ProtocolError::op(
                        "envelope_missing_key",
                        index,
                        "each choice requires label",
                    )
                })?;
                let label_text = label_value.as_str().ok_or_else(|| {
                    ProtocolError::op(
                        "envelope_wrong_type",
                        index,
                        "choice label must be a string",
                    )
                })?;
                let emoji = match entry_map.get("emoji") {
                    None => None,
                    Some(value) => Some(
                        value
                            .as_str()
                            .ok_or_else(|| {
                                ProtocolError::op(
                                    "envelope_wrong_type",
                                    index,
                                    "choice emoji must be a string",
                                )
                            })?
                            .to_owned(),
                    ),
                };
                let parent =
                    optional_parent_value(entry_map.get("parent"), index)?;
                let description =
                    optional_description(entry_map.get("description"), index)?;
                let rules =
                    optional_choice_rules(entry_map.get("rules"), index)?;
                drafts.push(ChoiceDraft {
                    label: label_text.to_owned(),
                    emoji,
                    description,
                    parent,
                    rules,
                });
            }
            drafts
        }
    };
    if kind == "choices" && choices.is_empty() && restore_key.is_none() {
        return Err(ProtocolError::op(
            "envelope_missing_key",
            index,
            "choices-kind field.add requires a nonempty choices array",
        ));
    }
    if kind != "choices" && !choices.is_empty() {
        return Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "choices are only valid for kind choices",
        ));
    }
    if let Some(values) = restore_values.as_ref() {
        if restore_key.is_none() {
            return Err(ProtocolError::op(
                "envelope_wrong_type",
                index,
                "restore_values requires restore_key",
            ));
        }
        if kind != "choices" && !values.is_empty() {
            return Err(ProtocolError::op(
                "envelope_wrong_type",
                index,
                "restore_values is only valid for kind choices",
            ));
        }
        if values.len() != choices.len() {
            return Err(ProtocolError::op(
                "envelope_wrong_type",
                index,
                "restore_values length must match choices length",
            ));
        }
    }
    Ok(Op::FieldAdd {
        label,
        kind,
        list,
        suggest,
        description,
        always_sets,
        position,
        choices,
        restore_key,
        restore_values,
    })
}

fn parse_field_set(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(mapping, &["op", "field", "set", "unset"], index)?;
    let field = required_string(mapping, "field", index)?;
    let set = parse_set_map(mapping, "set", index)?;
    let unset = parse_unset_vec(mapping, "unset", index)?;
    if set.is_empty() && unset.is_empty() {
        return Err(ProtocolError::op(
            "envelope_missing_key",
            index,
            "field.set requires set and/or unset",
        ));
    }
    Ok(Op::FieldSet { field, set, unset })
}

fn parse_field_move(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(mapping, &["op", "field", "position"], index)?;
    let field = required_string(mapping, "field", index)?;
    let position = required_position(mapping, "position", index)?;
    Ok(Op::FieldMove { field, position })
}

fn parse_field_remove(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(mapping, &["op", "field"], index)?;
    let field = required_string(mapping, "field", index)?;
    Ok(Op::FieldRemove { field })
}

fn parse_choice_add(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(
        mapping,
        &[
            "op",
            "field",
            "label",
            "emoji",
            "description",
            "parent",
            "position",
            "restore_value",
            "rules",
        ],
        index,
    )?;
    let field = required_string(mapping, "field", index)?;
    let label = required_string(mapping, "label", index)?;
    let emoji = optional_string(mapping, "emoji", index)?;
    let description = optional_description(mapping.get("description"), index)?;
    let parent = optional_parent_value(mapping.get("parent"), index)?;
    let position = optional_position(mapping, "position", index)?;
    let restore_value = optional_string(mapping, "restore_value", index)?;
    let rules = optional_choice_rules(mapping.get("rules"), index)?;
    Ok(Op::ChoiceAdd {
        field,
        label,
        emoji,
        description,
        rules,
        parent,
        position,
        restore_value,
    })
}

fn parse_choice_set(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(
        mapping,
        &["op", "field", "value", "set", "unset"],
        index,
    )?;
    let field = required_string(mapping, "field", index)?;
    let value = required_string(mapping, "value", index)?;
    let mut set = parse_set_map(mapping, "set", index)?;
    if let Some(rules) = set.get("rules")
        && !rules.is_null()
    {
        validate_choice_rules(rules, index)?;
    }
    let unset = parse_unset_vec(mapping, "unset", index)?;
    if unset.iter().any(|key| key != "rules") {
        return Err(ProtocolError::op(
            "envelope_unknown_key",
            index,
            "choice.set only supports unset: [\"rules\"]",
        ));
    }
    if unset.iter().any(|key| set.contains_key(key)) {
        return Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "choice.set cannot set and unset the same key",
        ));
    }
    if unset.iter().any(|key| key == "rules") {
        set.insert("rules".to_owned(), JsonValue::Null);
    }
    if set.is_empty() {
        return Err(ProtocolError::op(
            "envelope_missing_key",
            index,
            "choice.set requires set with label, emoji, description, and/or parent",
        ));
    }
    Ok(Op::ChoiceSet { field, value, set })
}

fn optional_choice_rules(
    value: Option<&JsonValue>,
    index: usize,
) -> Result<Option<JsonValue>, ProtocolError> {
    match value {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => {
            validate_choice_rules(value, index)?;
            Ok(Some(value.clone()))
        }
    }
}

fn validate_choice_rules(
    value: &JsonValue,
    index: usize,
) -> Result<(), ProtocolError> {
    let object = value.as_object().ok_or_else(|| {
        ProtocolError::op(
            "envelope_wrong_type",
            index,
            "rules must be an object or null",
        )
    })?;
    for key in object.keys() {
        if key != "set" && key != "require" {
            return Err(ProtocolError::op(
                "envelope_unknown_key",
                index,
                format!("unknown choice rule key {key:?}"),
            ));
        }
    }
    if let Some(set) = object.get("set")
        && !set.is_object()
    {
        return Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "rules.set must be an object",
        ));
    }
    if let Some(require) = object.get("require") {
        let array = require.as_array().ok_or_else(|| {
            ProtocolError::op(
                "envelope_wrong_type",
                index,
                "rules.require must be an array of field keys",
            )
        })?;
        if array.iter().any(|value| !value.is_string()) {
            return Err(ProtocolError::op(
                "envelope_wrong_type",
                index,
                "each rules.require entry must be a string",
            ));
        }
    }
    Ok(())
}

fn optional_string_array(
    value: Option<&JsonValue>,
    key: &str,
    index: usize,
) -> Result<Option<Vec<String>>, ProtocolError> {
    match value {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => {
            let array = value.as_array().ok_or_else(|| {
                ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    format!("{key} must be an array of strings or null"),
                )
            })?;
            array
                .iter()
                .map(|item| {
                    item.as_str().map(str::to_owned).ok_or_else(|| {
                        ProtocolError::op(
                            "envelope_wrong_type",
                            index,
                            format!("each {key} entry must be a string"),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some)
        }
    }
}

/// Keep absent and explicit `null` distinct. The update operation layer
/// validates strings and normalizes their contents.
fn optional_description(
    value: Option<&JsonValue>,
    index: usize,
) -> Result<Option<Option<String>>, ProtocolError> {
    match value {
        None => Ok(None),
        Some(JsonValue::Null) => Ok(Some(None)),
        Some(JsonValue::String(text)) => Ok(Some(Some(text.clone()))),
        Some(_) => Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "description must be a string or null",
        )),
    }
}

/// `parent` on choice ops: a non-empty string, or JSON null / omitted for none.
fn optional_parent_value(
    value: Option<&JsonValue>,
    index: usize,
) -> Result<Option<String>, ProtocolError> {
    match value {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(text)) => {
            if text.is_empty() {
                return Err(ProtocolError::op(
                    "envelope_wrong_type",
                    index,
                    "parent must be a non-empty choice key or null",
                ));
            }
            Ok(Some(text.clone()))
        }
        Some(_) => Err(ProtocolError::op(
            "envelope_wrong_type",
            index,
            "parent must be a string or null",
        )),
    }
}

fn parse_choice_move(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(
        mapping,
        &["op", "field", "value", "position"],
        index,
    )?;
    let field = required_string(mapping, "field", index)?;
    let value = required_string(mapping, "value", index)?;
    let position = required_position(mapping, "position", index)?;
    Ok(Op::ChoiceMove {
        field,
        value,
        position,
    })
}

fn parse_choice_remove(
    mapping: &serde_json::Map<String, JsonValue>,
    index: usize,
) -> Result<Op, ProtocolError> {
    reject_unknown_op_keys(mapping, &["op", "field", "value"], index)?;
    let field = required_string(mapping, "field", index)?;
    let value = required_string(mapping, "value", index)?;
    Ok(Op::ChoiceRemove { field, value })
}

/// Reject duplicate JSON object keys anywhere in the envelope.
///
/// `serde_json` keeps the last duplicate, so scan the raw text: a string
/// followed by `:` inside an object is a key; two identical keys in one
/// object refuse the whole envelope.
pub(crate) fn check_duplicate_keys(text: &str) -> Result<(), ProtocolError> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut stack: Vec<ObjectFrame> = Vec::new();
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() || byte == b':' || byte == b',' {
            index += 1;
            continue;
        }
        if byte == b'{' {
            stack.push(ObjectFrame {
                kind: FrameKind::Object,
                keys: HashSet::new(),
            });
            index += 1;
            continue;
        }
        if byte == b'[' {
            stack.push(ObjectFrame {
                kind: FrameKind::Array,
                keys: HashSet::new(),
            });
            index += 1;
            continue;
        }
        if byte == b'}' || byte == b']' {
            stack.pop();
            index += 1;
            continue;
        }
        if byte == b'"' {
            let (parsed, next) =
                parse_json_string(text, index).map_err(|message| {
                    ProtocolError::envelope("envelope_malformed", message)
                })?;
            let mut cursor = next;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            let is_key = cursor < bytes.len()
                && bytes[cursor] == b':'
                && matches!(
                    stack.last(),
                    Some(frame) if frame.kind == FrameKind::Object
                );
            if is_key {
                let frame = stack.last_mut().expect("object frame");
                if !frame.keys.insert(parsed) {
                    return Err(ProtocolError::envelope(
                        "envelope_duplicate_key",
                        "envelope contains a duplicate JSON key",
                    ));
                }
            }
            index = next;
            continue;
        }
        if text[index..].starts_with("true")
            || text[index..].starts_with("false")
            || text[index..].starts_with("null")
        {
            if text[index..].starts_with("true") {
                index += 4;
            } else if text[index..].starts_with("false") {
                index += 5;
            } else {
                index += 4;
            }
            continue;
        }
        // Numbers and structural bytes advance one byte; malformed
        // content surfaces through the later serde_json parse.
        index += 1;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Object,
    Array,
}

struct ObjectFrame {
    kind: FrameKind,
    keys: HashSet<String>,
}

/// Parse one JSON string starting at the opening quote. Returns the
/// unescaped value and the byte offset just past the closing quote.
fn parse_json_string(
    text: &str,
    start: usize,
) -> Result<(String, usize), String> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return Err("expected opening quote".to_owned());
    }
    let mut output = String::new();
    let mut index = start + 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'"' {
            return Ok((output, index + 1));
        }
        if byte == b'\\' {
            index += 1;
            let escape = *bytes.get(index).ok_or_else(|| {
                "unterminated escape in JSON string".to_owned()
            })?;
            match escape {
                b'"' => output.push('"'),
                b'\\' => output.push('\\'),
                b'/' => output.push('/'),
                b'b' => output.push('\u{0008}'),
                b'f' => output.push('\u{000C}'),
                b'n' => output.push('\n'),
                b'r' => output.push('\r'),
                b't' => output.push('\t'),
                b'u' => {
                    if index + 4 >= bytes.len() {
                        return Err("unterminated unicode escape".to_owned());
                    }
                    let hex = &text[index + 1..index + 5];
                    let code = u32::from_str_radix(hex, 16)
                        .map_err(|_| "invalid unicode escape".to_owned())?;
                    let character = char::from_u32(code)
                        .ok_or_else(|| "invalid unicode scalar".to_owned())?;
                    output.push(character);
                    index += 4;
                }
                _ => {
                    return Err("invalid escape in JSON string".to_owned());
                }
            }
            index += 1;
        } else {
            let character = text[index..]
                .chars()
                .next()
                .ok_or_else(|| "unterminated JSON string".to_owned())?;
            output.push(character);
            index += character.len_utf8();
        }
    }
    Err("unterminated JSON string".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_ops_are_a_valid_no_op() {
        let envelope = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:abc","ops":[]}"#,
        )
        .expect("empty ops parse");
        assert!(envelope.ops.is_empty());
    }

    #[test]
    fn duplicate_keys_refuse_the_envelope() {
        let error = parse_envelope(
            r#"{"schema_version":1,"schema_version":1,"expect":"sha256:x","ops":[]}"#,
        )
        .expect_err("duplicate top-level keys refuse");
        assert_eq!(error.code, "envelope_duplicate_key");
        let nested = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.move","field":"a","field":"b","position":0}]}"#,
        )
        .expect_err("duplicate op keys refuse");
        assert_eq!(nested.code, "envelope_duplicate_key");
    }

    #[test]
    fn unknown_versions_ops_and_keys_refuse() {
        let version = parse_envelope(
            r#"{"schema_version":2,"expect":"sha256:x","ops":[]}"#,
        )
        .expect_err("unknown version refuses");
        assert_eq!(version.code, "envelope_unknown_version");
        let op = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.rename","field":"a"}]}"#,
        )
        .expect_err("unknown op refuses");
        assert_eq!(op.code, "envelope_unknown_op");
        let key = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.move","field":"a","position":0,"extra":1}]}"#,
        )
        .expect_err("unknown key refuses");
        assert_eq!(key.code, "envelope_unknown_key");
    }

    #[test]
    fn wrong_types_and_malformed_input_refuse() {
        let wrong = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.move","field":"a","position":"0"}]}"#,
        )
        .expect_err("string position refuses");
        assert_eq!(wrong.code, "envelope_wrong_type");
        let malformed = parse_envelope(r#"{"schema_version":1,"#)
            .expect_err("truncated JSON refuses");
        assert_eq!(malformed.code, "envelope_malformed");
    }

    #[test]
    fn stdin_convention_is_documented_for_the_command_layer() {
        // `-i -` reads stdin and omitted `-i` means the same; the
        // envelope itself carries no file semantics, only ops.
        let envelope = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.move","field":"a","position":0}]}"#,
        )
        .expect("move parses");
        assert_eq!(envelope.ops[0].name(), "field.move");
    }

    #[test]
    fn restoration_metadata_is_typed_and_limited_to_schema_key_paths() {
        let envelope = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.set","field":"status","set":{"label":"State"},"restore":{"spans":[{"key_path":"record.fields.status.label","expected":"      label: State\n","prior":"      label: \"Status\"\n"}]}}]}"#,
        )
        .expect("scoped restoration parses");
        let span = &envelope.restorations[0].as_ref().unwrap().spans[0];
        assert_eq!(span.key_path, "record.fields.status.label");
        assert_eq!(span.expected.as_deref(), Some("      label: State\n"));
        assert_eq!(span.after, None);
        assert_eq!(span.before, None);

        let walk_locator = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"walk_by.set","field":null,"restore":{"spans":[{"key_path":"walk_by","expected":null,"prior":"walk_by: status\n","after":"summary","before":"record"}]}}]}"#,
        )
        .expect("walk_by locators parse");
        let located = &walk_locator.restorations[0].as_ref().unwrap().spans[0];
        assert_eq!(located.after, Some(Some("summary".to_owned())));
        assert_eq!(located.before, Some(Some("record".to_owned())));

        let start_slot = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"walk_by.set","field":null,"restore":{"spans":[{"key_path":"walk_by","expected":null,"prior":"walk_by: status\n","after":null,"before":"type"}]}}]}"#,
        )
        .expect("null after locator parses");
        assert_eq!(
            start_slot.restorations[0].as_ref().unwrap().spans[0].after,
            Some(None)
        );

        let nested_locator = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.set","field":"status","set":{"label":"State"},"restore":{"spans":[{"key_path":"record.fields.status.label","expected":null,"prior":"x","after":"summary"}]}}]}"#,
        )
        .expect_err("locators on nested paths refuse");
        assert_eq!(nested_locator.code, "envelope_wrong_type");

        let forged = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.set","field":"status","set":{"label":"State"},"restore":{"spans":[{"key_path":"../summary","expected":null,"prior":"x"}]}}]}"#,
        )
        .expect_err("arbitrary path refuses");
        assert_eq!(forged.code, "envelope_wrong_type");

        let numbered = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.set","field":"section","set":{"numbered":true},"restore":{"spans":[{"key_path":"record.fields.section.numbered","expected":"      numbered: true\n","prior":null}]}}]}"#,
        )
        .expect("numbered restore path parses");
        assert_eq!(
            numbered.restorations[0].as_ref().unwrap().spans[0].key_path,
            "record.fields.section.numbered"
        );
    }

    #[test]
    fn prose_set_keeps_omitted_apart_from_null() {
        let parse = |op: &str| {
            parse_envelope(&format!(
                r#"{{"schema_version":1,"expect":"sha256:a","ops":[{op}]}}"#
            ))
        };
        let op = |text: &str| parse(text).expect(text).ops.remove(0);
        assert_eq!(
            op(r#"{"op":"prose.set","note":"[[post]]"}"#),
            Op::ProseSet {
                note: Some("[[post]]".to_owned()),
                section_field: None,
                sections: None,
                restore_absent: None,
            }
        );
        let cleared = Op::ProseSet {
            note: Some("[[post]]".to_owned()),
            section_field: Some(None),
            sections: Some(Vec::new()),
            restore_absent: None,
        };
        for sections in ["null", "{}"] {
            assert_eq!(
                op(&format!(
                    r#"{{"op":"prose.set","note":"[[post]]","section_field":null,"sections":{sections}}}"#
                )),
                cleared
            );
        }
        for (bad, code) in [
            (r#"{"op":"prose.set"}"#, "envelope_missing_key"),
            (r#"{"op":"prose.set","note":7}"#, "envelope_wrong_type"),
            (
                r#"{"op":"prose.set","note":"[[p]]","sections":["intro"]}"#,
                "envelope_wrong_type",
            ),
            (
                r#"{"op":"prose.set","note":"[[p]]","sections":{"intro":null}}"#,
                "envelope_wrong_type",
            ),
            (
                r#"{"op":"prose.set","note":null,"section_field":"section"}"#,
                "envelope_wrong_type",
            ),
            (
                r#"{"op":"prose.set","note":"[[p]]","heading":"x"}"#,
                "envelope_unknown_key",
            ),
        ] {
            assert_eq!(parse(bad).expect_err(bad).code, code, "{bad}");
        }
    }

    #[test]
    fn field_add_does_not_take_numbered() {
        let error = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.add","label":"Section","kind":"choices","numbered":true,"description":null,"choices":[{"label":"A","description":null}]}]}"#,
        )
        .expect_err("field.add numbered refuses");
        assert_eq!(error.code, "envelope_unknown_key");
    }

    #[test]
    fn choice_parent_wire_fields_parse() {
        let added = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"choice.add","field":"section","label":"Macros","parent":"what","description":"Reusable code."}]}"#,
        )
        .expect("choice.add parent parses");
        match &added.ops[0] {
            Op::ChoiceAdd {
                parent: Some(parent),
                description: Some(Some(description)),
                ..
            } => {
                assert_eq!(parent, "what");
                assert_eq!(description, "Reusable code.");
            }
            other => panic!("expected choice.add, got {other:?}"),
        }

        let cleared = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"choice.set","field":"section","value":"macros","set":{"parent":null}}]}"#,
        )
        .expect("choice.set parent null parses");
        match &cleared.ops[0] {
            Op::ChoiceSet { set, .. } => {
                assert_eq!(set.get("parent"), Some(&JsonValue::Null));
            }
            other => panic!("expected choice.set, got {other:?}"),
        }

        let draft = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.add","label":"Section","kind":"choices","choices":[{"label":"Macros","parent":"what","description":"Reusable code."},{"label":"What","description":null}]}]}"#,
        )
        .expect("field.add choice parent parses");
        match &draft.ops[0] {
            Op::FieldAdd { choices, .. } => {
                assert_eq!(choices[0].parent.as_deref(), Some("what"));
                assert_eq!(
                    choices[0].description.as_ref().and_then(Option::as_deref),
                    Some("Reusable code.")
                );
                assert_eq!(choices[1].parent, None);
                assert_eq!(choices[1].description, Some(None));
            }
            other => panic!("expected field.add, got {other:?}"),
        }
    }

    #[test]
    fn choice_rule_and_always_sets_fields_parse_add_set_and_unset() {
        let envelope = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[
              {"op":"field.add","label":"Status","kind":"choices","description":null,"always_sets":["category"],"choices":[{"label":"Liked","description":null,"rules":{"set":{"category":"Ramen"},"require":["location"]}}]},
              {"op":"choice.set","field":"status","value":"liked","unset":["rules"]}
            ]}"#,
        )
        .expect("rule metadata parses");
        let Op::FieldAdd {
            always_sets,
            choices,
            ..
        } = &envelope.ops[0]
        else {
            panic!("field.add expected")
        };
        assert_eq!(
            always_sets.as_deref(),
            Some(["category".to_owned()].as_slice())
        );
        assert_eq!(
            choices[0].rules.as_ref().unwrap()["set"]["category"],
            "Ramen"
        );
        assert_eq!(
            choices[0].rules.as_ref().unwrap()["require"][0],
            "location"
        );
        let Op::ChoiceSet { set, .. } = &envelope.ops[1] else {
            panic!("choice.set expected")
        };
        assert!(
            set["rules"].is_null(),
            "unset is normalized to clearing null"
        );

        let bad = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"choice.add","field":"status","label":"Liked","description":null,"rules":{"set":[]}}]}"#,
        )
        .expect_err("rules.set must be an object");
        assert_eq!(bad.code, "envelope_wrong_type");
    }

    #[test]
    fn field_add_distinguishes_omitted_from_explicit_null_description() {
        let parsed = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"field.add","label":"Visit date","description":"The most recent day we ate here."},{"op":"field.add","label":"Rating","description":null},{"op":"field.add","label":"Notes"}]}"#,
        )
        .expect("field descriptions parse");
        assert_eq!(
            parsed.ops,
            vec![
                Op::FieldAdd {
                    label: "Visit date".to_owned(),
                    kind: "text".to_owned(),
                    list: false,
                    suggest: false,
                    description: Some(Some(
                        "The most recent day we ate here.".to_owned()
                    )),
                    position: None,
                    choices: Vec::new(),
                    always_sets: None,
                    restore_key: None,
                    restore_values: None,
                },
                Op::FieldAdd {
                    label: "Rating".to_owned(),
                    kind: "text".to_owned(),
                    list: false,
                    suggest: false,
                    description: Some(None),
                    position: None,
                    choices: Vec::new(),
                    always_sets: None,
                    restore_key: None,
                    restore_values: None,
                },
                Op::FieldAdd {
                    label: "Notes".to_owned(),
                    kind: "text".to_owned(),
                    list: false,
                    suggest: false,
                    description: None,
                    position: None,
                    choices: Vec::new(),
                    always_sets: None,
                    restore_key: None,
                    restore_values: None,
                },
            ]
        );
    }

    #[test]
    fn choice_add_distinguishes_omitted_description_from_explicit_null() {
        let omitted = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"choice.add","field":"status","label":"Regular"}]}"#,
        )
        .expect("omitted description parses");
        let explicit_null = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:x","ops":[{"op":"choice.add","field":"status","label":"Regular","description":null}]}"#,
        )
        .expect("null description parses");
        assert!(matches!(
            &omitted.ops[0],
            Op::ChoiceAdd {
                description: None,
                ..
            }
        ));
        assert!(matches!(
            &explicit_null.ops[0],
            Op::ChoiceAdd {
                description: Some(None),
                ..
            }
        ));
    }
}
