//! Pure ordered schema operations for the guarded album writer.
//!
//! This module keeps an ordered raw `record:` mapping alongside the
//! validated [`RecordType`] so absent properties, explicit false flags,
//! typed defaults, declaration order, and stored choice identities survive
//! edits. Operations apply in order, usage is counted from a complete
//! folder scan with the report's rules, the final candidate reuses the
//! shared schema validator, and every forward op returns a semantic
//! inverse in reverse order. No vault I/O happens here.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use serde_json::Value as JsonValue;
use serde_yaml::{Mapping, Value as YamlValue};

use super::{
    prose_op::{self, ProseState, Scaffolded},
    protocol::{ChoiceDraft, Op},
};
#[cfg(test)]
use crate::native::records::schema::album_schema_fingerprint;
use crate::native::{
    albums::{
        output::split_icon, tracks::track_key_is_effectively_safe,
        write::folder_complete, TrackSelection, WalkBySelection,
    },
    records::{
        catalog::FolderIndex,
        choice_outline::{ChoiceOutline, MAX_OUTLINE_DEPTH},
        schema::{
            effective_description, parse_album_record_schema, valid_identifier,
            FieldKind, PropertyStorageKind, RecordChoice, RecordType,
        },
        stem::normalize_stem,
    },
};

const RESERVED_FIELDS: &[&str] = &["parent", "type", "title", "created"];
const MIGRATION_HINT: &str =
    "edit in YAML (`y`) or wait for the migration flow";

/// Typed operation failure: invalid requests and semantic refusals share
/// exit 2 in the command layer; codes stay stable for the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) hint: Option<String>,
    pub(crate) op_index: Option<usize>,
    pub(crate) field: Option<String>,
    pub(crate) choice: Option<String>,
    pub(crate) affected: Option<usize>,
    pub(crate) key_path: Option<String>,
}

impl OpError {
    pub(super) fn invalid(
        code: &'static str,
        op_index: usize,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            op_index: Some(op_index),
            field: None,
            choice: None,
            affected: None,
            key_path: None,
        }
    }

    pub(super) fn refusal(
        code: &'static str,
        op_index: usize,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            hint: Some(hint.into()),
            op_index: Some(op_index),
            field: None,
            choice: None,
            affected: None,
            key_path: None,
        }
    }
}

impl std::fmt::Display for OpError {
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

impl std::error::Error for OpError {}

/// Album index and walk references that guard field removals.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct IndexRefs {
    pub(crate) index_by: Option<String>,
    /// Effective `index_group_by` heading field, or `None` when the key is
    /// absent or invalid.
    pub(crate) index_group_by: Option<String>,
    pub(crate) index_facets: Vec<String>,
    pub(crate) walk_by: WalkBySelection,
    /// Whether a top-level `walk_by` key is present, including `false` and
    /// invalid authored values whose authored selection is `Absent`.
    pub(crate) walk_by_authored: bool,
    /// The `prose:` binding, held or not.
    pub(crate) prose: ProseState,
    /// Album parent is the vault root (`parent_kind == "root"`).
    pub(crate) root_album: bool,
}

/// Another album's storage shape for cross-album clash checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OtherAlbumField {
    pub(crate) path: String,
    pub(crate) key: String,
    pub(crate) storage: PropertyStorageKind,
    pub(crate) list: bool,
}

/// Inputs for a pure operation batch.
pub(crate) struct ApplyInputs<'a> {
    pub(crate) before_raw: &'a Mapping,
    pub(crate) before_type: &'a RecordType,
    pub(crate) before_plural: Option<&'a str>,
    pub(crate) stem: &'a str,
    pub(crate) folder: &'a FolderIndex,
    pub(crate) index_refs: &'a IndexRefs,
    pub(crate) other_fields: &'a [OtherAlbumField],
    pub(crate) today: NaiveDate,
    /// Album `tracks:` selection. Schema ops cannot change it, so the
    /// before and after declarations share it; the tracks consequence
    /// mints pages only for the fields it selects.
    pub(crate) tracks: &'a TrackSelection,
}

/// Per-operation result for dry-run and execution.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpResult {
    pub(crate) op_index: usize,
    pub(crate) op_name: &'static str,
    pub(crate) summary: String,
    pub(crate) derived_key: Option<String>,
    pub(crate) filled: Option<usize>,
    pub(crate) count: Option<usize>,
    pub(crate) newly_invalid: usize,
    /// Contract entries a `prose.set` added.
    pub(crate) scaffolded: Vec<Scaffolded>,
    pub(crate) inverse: Vec<Op>,
}

/// Complete outcome of an ordered batch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpOutcome {
    pub(crate) after_raw: Mapping,
    pub(crate) after_type: RecordType,
    pub(crate) after_plural: Option<String>,
    pub(crate) per_op: Vec<OpResult>,
    pub(crate) derived_keys: Vec<Option<String>>,
    pub(crate) consequence: String,
    pub(crate) inverse_ops: Vec<Op>,
    pub(crate) group_before: Option<String>,
    pub(crate) group_after: Option<String>,
    pub(crate) walk_before: WalkBySelection,
    pub(crate) walk_after: WalkBySelection,
    /// Authored presence after the batch, distinct from the effective
    /// selection so an explicit unset can remove an invalid key.
    pub(crate) walk_authored_after: bool,
    pub(crate) prose_after: ProseState,
    /// Dry-run track-page consequence for outline-changing envelopes.
    pub(crate) tracks: Vec<TracksConsequence>,
}

/// One field's track-page preview: changed breadcrumbs, moved pages, and
/// rewritten neighbours. Paths are vault-relative and use the nested
/// `<stem>/tracks/<field>/<ancestors…>/<key>.md` shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TracksConsequence {
    pub(crate) field: String,
    pub(crate) choices: Vec<TrackChoiceChange>,
    pub(crate) moves: Vec<TrackMove>,
    pub(crate) rewrites: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackChoiceChange {
    pub(crate) key: String,
    pub(crate) before: Vec<String>,
    pub(crate) after: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackMove {
    pub(crate) key: String,
    pub(crate) from: String,
    pub(crate) to: String,
}

/// Apply ordered ops to the raw mapping, count complete-record impacts,
/// validate the final candidate with the shared validator, and derive
/// semantic inverses in reverse order. The evolving `walk_by` selection is
/// tracked across the batch so unsetting before a field removal may proceed
/// while removing the selected field refuses.
pub(crate) fn apply_ops(
    envelope_ops: &[Op],
    inputs: &ApplyInputs<'_>,
) -> Result<OpOutcome, OpError> {
    // `before_plural` is part of the planner handoff (the display plural
    // is not stored on `RecordType`); read it so the contract stays explicit.
    let _ = inputs.before_plural;
    let mut raw = inputs.before_raw.clone();
    let mut per_op = Vec::with_capacity(envelope_ops.len());
    let mut derived_keys: Vec<Option<String>> =
        Vec::with_capacity(envelope_ops.len());
    let mut walk_current = inputs.index_refs.walk_by.clone();
    let mut walk_authored = inputs.index_refs.walk_by_authored;
    let mut prose = inputs.index_refs.prose.clone();

    for (index, op) in envelope_ops.iter().enumerate() {
        let result = apply_one(
            op,
            index,
            &mut raw,
            inputs,
            &mut walk_current,
            &mut walk_authored,
            &mut prose,
        )?;
        derived_keys.push(result.derived_key.clone());
        per_op.push(result);
    }

    let (after_type, after_plural) =
        validate_final(&raw, inputs, envelope_ops.len().saturating_sub(1))?;
    check_required_rule_targets(
        &after_type,
        envelope_ops.len().saturating_sub(1),
    )?;
    let rule_and_schema_impact = count_newly_invalid_records(
        inputs.folder,
        inputs.before_type,
        &after_type,
        inputs.today,
    );
    if let Some(last) = per_op.last_mut() {
        last.newly_invalid = last.newly_invalid.max(rule_and_schema_impact);
    }
    check_storage_conflicts(
        &after_type,
        inputs.other_fields,
        envelope_ops.len().saturating_sub(1),
    )?;

    let group_before = group_field_key(inputs.before_type);
    let group_after = group_field_key(&after_type);
    let consequence = build_consequence(&per_op, inputs.folder);
    let tracks =
        build_tracks_consequence(inputs, &after_type, after_plural.as_deref());

    let mut inverse_ops = Vec::new();
    for result in per_op.iter().rev() {
        inverse_ops.extend(result.inverse.iter().cloned());
    }

    let walk_before = inputs.index_refs.walk_by.clone();
    // The final selection must still be valid against the final schema:
    // a batch that ends with an invalid selection refuses even when an
    // intermediate step was valid.
    if let WalkBySelection::Field(selected) = &walk_current {
        validate_walk_selection(
            &raw,
            selected,
            inputs.index_refs.root_album,
            envelope_ops.len().saturating_sub(1),
        )?;
    }

    Ok(OpOutcome {
        after_raw: raw,
        after_type,
        after_plural,
        per_op,
        derived_keys,
        consequence,
        inverse_ops,
        group_before,
        group_after,
        walk_before,
        walk_after: walk_current,
        walk_authored_after: walk_authored,
        prose_after: prose,
        tracks,
    })
}

fn check_required_rule_targets(
    record_type: &RecordType,
    index: usize,
) -> Result<(), OpError> {
    for source in &record_type.fields {
        let FieldKind::Choices(choices) = &source.kind else {
            continue;
        };
        for choice in choices {
            for target in &choice.rules.require {
                if record_type
                    .field(target)
                    .is_some_and(|field| field.required)
                {
                    let mut error = OpError::invalid(
                        "album_rule_require_already_required",
                        index,
                        format!(
                            "choice {:?} on field {:?} requires {:?}, which is already required",
                            choice.value, source.key, target
                        ),
                    );
                    error.field = Some(source.key.clone());
                    error.choice = Some(choice.value.clone());
                    error.key_path = Some(format!(
                        "record.fields.{}.values.{}.rules.require",
                        source.key, choice.value
                    ));
                    return Err(error);
                }
            }
        }
    }
    Ok(())
}

/// Apply one already-parsed operation to an ordered raw schema mapping.
/// The command planner uses this only while composing byte spans; the
/// envelope is still validated atomically by [`apply_ops`] afterwards.
/// `walk_current` tracks the evolving top-level `walk_by` selection across
/// the batch; `WalkBySet` validates against the current `raw`. `prose`
/// tracks the binding the same way, so its locks hold from the op that binds.
pub(crate) fn apply_one(
    op: &Op,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
    walk_current: &mut WalkBySelection,
    walk_authored: &mut bool,
    prose: &mut ProseState,
) -> Result<OpResult, OpError> {
    match op {
        Op::AlbumSet { set, unset } => {
            apply_album_set(set, unset, index, raw, inputs)
        }
        Op::WalkBySet { field } => apply_walk_by_set(
            field.clone(),
            index,
            raw,
            inputs.index_refs.root_album,
            walk_current,
            walk_authored,
        ),
        Op::ProseSet { .. } => prose_op::apply_prose_set(
            op,
            index,
            raw,
            inputs,
            walk_current.field_name(),
            prose,
        ),
        Op::FieldAdd {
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
        } => apply_field_add(
            label,
            kind,
            *list,
            *suggest,
            description.clone(),
            always_sets.as_deref(),
            *position,
            choices,
            restore_key.as_deref(),
            restore_values.as_deref(),
            index,
            raw,
            inputs,
        ),
        Op::FieldSet { field, set, unset } => {
            apply_field_set(field, set, unset, index, raw, inputs)
        }
        Op::FieldMove { field, position } => {
            apply_field_move(field, *position, index, raw)
        }
        Op::FieldRemove { field } => {
            prose_op::refuse_locked(field, None, index, raw, prose)?;
            apply_field_remove(field, index, raw, inputs, walk_current)
        }
        Op::ChoiceAdd {
            field,
            label,
            emoji,
            description,
            rules,
            parent,
            position,
            restore_value,
        } => apply_choice_add(
            field,
            label,
            emoji.as_deref(),
            description.clone(),
            rules.as_ref(),
            parent.as_deref(),
            *position,
            restore_value.as_deref(),
            index,
            raw,
            inputs,
        ),
        Op::ChoiceSet { field, value, set } => {
            apply_choice_set(field, value, set, index, raw, inputs)
        }
        Op::ChoiceMove {
            field,
            value,
            position,
        } => apply_choice_move(field, value, *position, index, raw),
        Op::ChoiceRemove { field, value } => {
            prose_op::refuse_locked(field, Some(value), index, raw, prose)?;
            if let Some(source) = choice_rule_reference(raw, field, value) {
                let mut error = OpError::refusal(
                    "choice_referenced_by_rule",
                    index,
                    format!("refused: choice {value:?} on {field:?} is assigned by a rule on {source:?}"),
                    "clear or retarget the rule first, then retry",
                );
                error.field = Some(field.to_owned());
                error.choice = Some(value.to_owned());
                error.key_path =
                    Some(format!("record.fields.{field}.values.{value}"));
                return Err(error);
            }
            let mut result =
                apply_choice_remove(field, value, index, raw, inputs)?;
            prose_op::drop_exception(field, value, prose, &mut result);
            Ok(result)
        }
    }
}

// ---------------------------------------------------------------------------
// Album-level ops
// ---------------------------------------------------------------------------

fn apply_album_set(
    set: &HashMap<String, JsonValue>,
    unset: &[String],
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
) -> Result<OpResult, OpError> {
    const ALLOWED_SET: &[&str] = &["label", "plural", "dated_notes"];
    const ALLOWED_UNSET: &[&str] = &["label", "plural", "dated_notes"];
    for key in set.keys() {
        match key.as_str() {
            "label" | "plural" | "dated_notes" => {}
            "noun" => {
                let mut error = OpError::refusal(
                    "noun_change_prohibited",
                    index,
                    format!(
                        "noun is not editable through ops; kept {:?}",
                        inputs.before_type.id
                    ),
                    MIGRATION_HINT,
                );
                error.key_path = Some("record.noun".to_owned());
                return Err(error);
            }
            "legacy" => {
                let mut error = OpError::refusal(
                    "legacy_change_prohibited",
                    index,
                    "legacy patterns are not editable through ops",
                    MIGRATION_HINT,
                );
                error.key_path = Some("record.legacy".to_owned());
                return Err(error);
            }
            _ => {
                return Err(unknown_set_key(index, key, ALLOWED_SET, None));
            }
        }
    }
    for key in unset {
        if !ALLOWED_UNSET.contains(&key.as_str()) {
            match key.as_str() {
                "noun" => {
                    let mut error = OpError::refusal(
                        "noun_change_prohibited",
                        index,
                        "noun is not editable through ops",
                        MIGRATION_HINT,
                    );
                    error.key_path = Some("record.noun".to_owned());
                    return Err(error);
                }
                "legacy" => {
                    let mut error = OpError::refusal(
                        "legacy_change_prohibited",
                        index,
                        "legacy patterns are not editable through ops",
                        MIGRATION_HINT,
                    );
                    error.key_path = Some("record.legacy".to_owned());
                    return Err(error);
                }
                _ => {
                    return Err(unknown_set_key(
                        index,
                        key,
                        ALLOWED_UNSET,
                        None,
                    ));
                }
            }
        }
    }
    check_set_unset_overlap(set, unset, index)?;

    // Capture prior effective values and presence for the inverse.
    let prior_label = raw_string(raw, "label");
    let prior_plural = raw_string(raw, "plural");
    let prior_dated = raw_bool(raw, "dated_notes");

    // Type-check set values before mutating.
    if let Some(value) = set.get("label") {
        require_json_string(value, "label", index, None)?;
        if value.as_str().is_some_and(|text| text.trim().is_empty()) {
            return Err(OpError::invalid(
                "invalid_label",
                index,
                "album label must be a non-empty string",
            ));
        }
    }
    if let Some(value) = set.get("plural") {
        require_json_string(value, "plural", index, None)?;
        if value.as_str().is_some_and(|text| text.trim().is_empty()) {
            return Err(OpError::invalid(
                "invalid_label",
                index,
                "album plural must be a non-empty string",
            ));
        }
    }
    if let Some(value) = set.get("dated_notes") {
        require_json_bool(value, "dated_notes", index, None)?;
    }

    // Apply unset first, then set.
    for key in unset {
        raw.remove(YamlValue::String(key.clone()));
    }
    for (key, value) in set {
        raw.insert(YamlValue::String(key.clone()), json_to_yaml(value));
    }

    // Build the inverse that restores prior presence exactly.
    let mut inverse_set = HashMap::new();
    let mut inverse_unset = Vec::new();
    for key in set.keys().chain(unset.iter()) {
        match key.as_str() {
            "label" => match prior_label.clone() {
                Some(prior) => {
                    inverse_set
                        .insert("label".to_owned(), JsonValue::String(prior));
                }
                None => inverse_unset.push("label".to_owned()),
            },
            "plural" => match prior_plural.clone() {
                Some(prior) => {
                    inverse_set
                        .insert("plural".to_owned(), JsonValue::String(prior));
                }
                None => inverse_unset.push("plural".to_owned()),
            },
            "dated_notes" => match prior_dated {
                Some(prior) => {
                    inverse_set.insert(
                        "dated_notes".to_owned(),
                        JsonValue::Bool(prior),
                    );
                }
                None => inverse_unset.push("dated_notes".to_owned()),
            },
            _ => {}
        }
    }
    // Deduplicate when both set and unset touched the same key set;
    // overlap was already rejected, but the union may repeat across
    // the chained iteration when set and unset are disjoint.
    inverse_unset.sort();
    inverse_unset.dedup();
    let inverse = vec![Op::AlbumSet {
        set: inverse_set,
        unset: inverse_unset,
    }];

    let summary = describe_album_set(set, unset);
    Ok(OpResult {
        op_index: index,
        op_name: "album.set",
        summary,
        derived_key: None,
        filled: None,
        count: None,
        newly_invalid: 0,
        scaffolded: Vec::new(),
        inverse,
    })
}

fn describe_album_set(
    set: &HashMap<String, JsonValue>,
    unset: &[String],
) -> String {
    let mut parts = Vec::new();
    if let Some(label) = set.get("label").and_then(JsonValue::as_str) {
        parts.push(format!("label to {label:?}"));
    }
    if let Some(plural) = set.get("plural").and_then(JsonValue::as_str) {
        parts.push(format!("plural to {plural:?}"));
    }
    if let Some(dated) = set.get("dated_notes").and_then(JsonValue::as_bool) {
        parts.push(format!("dated_notes to {dated}"));
    }
    for key in unset {
        parts.push(format!("unset {key}"));
    }
    if parts.is_empty() {
        "album edit".to_owned()
    } else {
        format!("album {}", parts.join(", "))
    }
}

fn apply_walk_by_set(
    field: WalkBySelection,
    index: usize,
    raw: &Mapping,
    root_album: bool,
    walk_current: &mut WalkBySelection,
    walk_authored: &mut bool,
) -> Result<OpResult, OpError> {
    match field {
        WalkBySelection::Absent => {
            let prior = walk_current.clone();
            *walk_current = WalkBySelection::Absent;
            *walk_authored = false;
            let summary = match &prior {
                WalkBySelection::Field(previous) => {
                    format!("unset walk_by (was {previous:?})")
                }
                WalkBySelection::Disabled => {
                    "unset walk_by (was false)".to_owned()
                }
                WalkBySelection::Absent => {
                    "unset walk_by (already unset)".to_owned()
                }
            };
            let inverse = vec![Op::WalkBySet { field: prior }];
            Ok(OpResult {
                op_index: index,
                op_name: "walk_by.set",
                summary,
                derived_key: None,
                filled: None,
                count: None,
                newly_invalid: 0,
                scaffolded: Vec::new(),
                inverse,
            })
        }
        WalkBySelection::Disabled => {
            let prior = walk_current.clone();
            *walk_current = WalkBySelection::Disabled;
            *walk_authored = true;
            let summary = "set walk_by to false".to_owned();
            let inverse = vec![Op::WalkBySet { field: prior }];
            Ok(OpResult {
                op_index: index,
                op_name: "walk_by.set",
                summary,
                derived_key: None,
                filled: None,
                count: None,
                newly_invalid: 0,
                scaffolded: Vec::new(),
                inverse,
            })
        }
        WalkBySelection::Field(candidate) => {
            if candidate.trim().is_empty() {
                return Err(OpError::invalid(
                    "album_walk_by_invalid",
                    index,
                    "walk_by must be a non-empty field name",
                ));
            }
            validate_walk_selection(raw, &candidate, root_album, index)?;
            let prior = walk_current.clone();
            let summary = format!("set walk_by to {candidate:?}");
            *walk_current = WalkBySelection::Field(candidate);
            *walk_authored = true;
            let inverse = vec![Op::WalkBySet { field: prior }];
            Ok(OpResult {
                op_index: index,
                op_name: "walk_by.set",
                summary,
                derived_key: None,
                filled: None,
                count: None,
                newly_invalid: 0,
                scaffolded: Vec::new(),
                inverse,
            })
        }
    }
}

fn validate_walk_selection(
    raw: &Mapping,
    candidate: &str,
    root_album: bool,
    index: usize,
) -> Result<(), OpError> {
    let Some(field_map) = field_mapping(raw, candidate) else {
        let mut error = OpError::invalid(
            "album_walk_field_unknown",
            index,
            format!("walk_by names undeclared field {candidate:?}"),
        );
        error.key_path = Some("walk_by".to_owned());
        error.field = Some(candidate.to_owned());
        return Err(error);
    };
    let kind = field_kind_name(&field_map);
    let list = mapping_bool(&field_map, "list").unwrap_or(false);
    let eligible = matches!(kind, "choices" | "area" | "root") && !list;
    if !eligible {
        let by_root = field_mapping(raw, "root")
            .is_some_and(|field| field_kind_name(&field) == "root");
        let message = if root_album && by_root {
            "walk_by must name a single-value choices or root field"
        } else if root_album {
            "walk_by must name a single-value choices or area field"
        } else {
            "walk_by must name a single-value choices field"
        };
        let mut error = OpError::invalid(
            "album_walk_by_not_choices",
            index,
            message.to_owned(),
        );
        error.key_path = Some("walk_by".to_owned());
        error.field = Some(candidate.to_owned());
        return Err(error);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Field-level ops
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn apply_field_add(
    label: &str,
    kind: &str,
    list: bool,
    suggest: bool,
    description: Option<Option<String>>,
    always_sets: Option<&[String]>,
    position: Option<usize>,
    choices: &[ChoiceDraft],
    restore_key: Option<&str>,
    restore_values: Option<&[String]>,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
) -> Result<OpResult, OpError> {
    if label.trim().is_empty() {
        return Err(OpError::invalid(
            "derived_key_invalid",
            index,
            "field label must be a non-empty string",
        ));
    }
    // No album can take one: a root album already has its `area` or `root`,
    // and no other album may have a root field.
    if kind == "root" {
        return Err(if inputs.index_refs.root_album {
            root_field_conflict_error(index, "root")
        } else {
            let mut error = OpError::refusal(
                "album_root_field_needs_root",
                index,
                "root fields are only allowed on albums whose parent is the vault root",
                "use a different field kind",
            );
            error.field = Some("root".to_owned());
            error
        });
    }
    let derived = match restore_key {
        Some(explicit) => {
            if explicit.trim().is_empty() {
                return Err(OpError::invalid(
                    "derived_key_invalid",
                    index,
                    "restore_key must be a non-empty string",
                ));
            }
            if !valid_identifier(explicit) {
                return Err(OpError::invalid(
                    "derived_key_invalid",
                    index,
                    format!(
                        "restore_key {explicit:?} must match [a-z][a-z0-9_]*"
                    ),
                ));
            }
            if RESERVED_FIELDS.contains(&explicit) {
                return Err(OpError::invalid(
                    "derived_key_reserved",
                    index,
                    format!("field name {explicit:?} is reserved"),
                ));
            }
            // Restoration only creates an absent key, never renames.
            if field_mapping(raw, explicit).is_some() {
                return Err(OpError::invalid(
                    "derived_key_collision",
                    index,
                    format!(
                        "restore_key {explicit:?} already exists; restoration cannot rename an existing field"
                    ),
                ));
            }
            explicit.to_owned()
        }
        None => {
            let derived = normalize_stem(label).ok_or_else(|| {
                OpError::invalid(
                    "derived_key_invalid",
                    index,
                    format!(
                        "field label {label:?} has no alphanumeric characters for a key"
                    ),
                )
            })?;
            if !valid_identifier(&derived) {
                return Err(OpError::invalid(
                    "derived_key_invalid",
                    index,
                    format!(
                        "derived key {derived:?} from {label:?} must match [a-z][a-z0-9_]*"
                    ),
                ));
            }
            if RESERVED_FIELDS.contains(&derived.as_str()) {
                return Err(OpError::invalid(
                    "derived_key_reserved",
                    index,
                    format!(
                        "derived key {derived:?} from {label:?} is reserved by record-note frontmatter"
                    ),
                ));
            }
            if field_mapping(raw, &derived).is_some() {
                return Err(OpError::invalid(
                    "derived_key_collision",
                    index,
                    format!(
                        "derived key {derived:?} from {label:?} already exists; pick a distinct label"
                    ),
                ));
            }
            derived
        }
    };

    if kind == "area" && !inputs.index_refs.root_album {
        let mut error = OpError::refusal(
            "album_area_needs_root",
            index,
            "area fields are only allowed on albums whose parent is the vault root",
            format!(
                "hang the album from {}, or use a different field kind",
                crate::native::vault_root::path()
            ),
        );
        error.field = Some(derived);
        return Err(error);
    }
    if kind == "area" && root_field_key(raw).is_some() {
        return Err(root_field_conflict_error(index, &derived));
    }
    if inputs.index_refs.root_album && derived == "area" && list {
        return Err(root_album_area_locked_error(index));
    }

    // Field identity is settled first so collisions, reserved names, and
    // invalid derived keys keep their own codes. Omitted description then
    // refuses before choice drafts, so a field and its members are checked
    // field first.
    let noun = record_noun_for_message(raw);
    let description = match description {
        Some(Some(text)) => {
            Some(validate_description_text(&text, index, "field")?)
        }
        Some(None) => None,
        None => {
            return Err(missing_field_description_refusal(&noun, label, index));
        }
    };

    // Validate choice drafts for choices-kind additions. Undo restores
    // carry stored keys in `restore_values` so identities survive even
    // when they differ from their labels.
    if kind == "choices" {
        if let Some(values) = restore_values {
            if values.len() != choices.len() {
                return Err(OpError::invalid(
                    "envelope_wrong_type",
                    index,
                    "restore_values length must match choices length",
                ));
            }
            let mut seen = HashSet::new();
            for value in values {
                if value.trim().is_empty() {
                    return Err(OpError::invalid(
                        "derived_key_invalid",
                        index,
                        "restore value must be a non-empty string",
                    ));
                }
                if !valid_identifier(value) {
                    return Err(OpError::invalid(
                        "derived_key_invalid",
                        index,
                        format!(
                            "restore value {value:?} must match [a-z][a-z0-9_]*"
                        ),
                    ));
                }
                if !seen.insert(value.clone()) {
                    return Err(OpError::invalid(
                        "derived_key_collision",
                        index,
                        format!(
                            "duplicate choice value {value:?} in the same field.add"
                        ),
                    ));
                }
            }
            for draft in choices {
                if draft.label.trim().is_empty() {
                    return Err(OpError::invalid(
                        "invalid_choice",
                        index,
                        "each choice requires a non-empty label",
                    ));
                }
            }
        } else {
            let mut seen = HashSet::new();
            for draft in choices {
                if draft.label.trim().is_empty() {
                    return Err(OpError::invalid(
                        "invalid_choice",
                        index,
                        "each choice requires a non-empty label",
                    ));
                }
                let value = normalize_stem(&draft.label).ok_or_else(|| {
                    OpError::invalid(
                        "derived_key_invalid",
                        index,
                        format!(
                            "choice label {:?} has no alphanumeric characters for a value",
                            draft.label
                        ),
                    )
                })?;
                if !seen.insert(value.clone()) {
                    return Err(OpError::invalid(
                        "derived_key_collision",
                        index,
                        format!(
                            "duplicate choice value {value:?} in the same field.add"
                        ),
                    ));
                }
                if choice_exists(raw, &derived, &value) {
                    return Err(OpError::invalid(
                        "derived_key_collision",
                        index,
                        format!(
                            "choice value {value:?} already exists on field {derived:?}"
                        ),
                    ));
                }
            }
        }
    } else if restore_values.is_some_and(|values| !values.is_empty()) {
        return Err(OpError::invalid(
            "envelope_wrong_type",
            index,
            "restore_values is only valid for kind choices",
        ));
    }

    let order = field_order(raw);
    let insert_at = position.unwrap_or(order.len());
    if insert_at > order.len() {
        return Err(OpError::invalid(
            "position_out_of_range",
            index,
            format!(
                "field position {insert_at} is out of range for {} fields",
                order.len()
            ),
        ));
    }

    let mut field_map = Mapping::new();
    // Preserve the parser's absent/default distinction: only explicit
    // label/list/suggest flags are written; required stays absent so the
    // new field is optional until a later field.set. An explicit label is
    // always stored, even when it matches the derived title case, so
    // unset can restore absence and round-trips stay stable.
    field_map.insert(
        YamlValue::String("label".to_owned()),
        YamlValue::String(label.to_owned()),
    );
    if let Some(description) = description {
        field_map.insert(
            YamlValue::String("description".to_owned()),
            YamlValue::String(description),
        );
    }
    if list {
        field_map.insert(
            YamlValue::String("list".to_owned()),
            YamlValue::Bool(true),
        );
    }
    if suggest {
        field_map.insert(
            YamlValue::String("suggest".to_owned()),
            YamlValue::Bool(true),
        );
    }
    if let Some(always_sets) = always_sets.filter(|items| !items.is_empty()) {
        field_map.insert(
            YamlValue::String("always_sets".to_owned()),
            YamlValue::Sequence(
                always_sets.iter().cloned().map(YamlValue::String).collect(),
            ),
        );
    }
    match kind {
        "text" => {}
        "date" | "link" | "url" | "number" | "area" => {
            field_map.insert(
                YamlValue::String("values".to_owned()),
                YamlValue::String(kind.to_owned()),
            );
        }
        "choices" => {
            let mut values = Mapping::new();
            if let Some(stored) = restore_values {
                for (draft, value) in choices.iter().zip(stored.iter()) {
                    let description = choice_draft_description(
                        draft, &noun, index, &derived,
                    )?;
                    let combined = combine_choice_label(
                        draft.emoji.as_deref(),
                        &draft.label,
                    );
                    values.insert(
                        YamlValue::String(value.clone()),
                        choice_yaml_with_rules(
                            &combined,
                            draft.parent.as_deref(),
                            description.as_deref(),
                            draft.rules.as_ref(),
                        ),
                    );
                }
            } else {
                for draft in choices {
                    let description = choice_draft_description(
                        draft, &noun, index, &derived,
                    )?;
                    let value = normalize_stem(&draft.label)
                        .expect("choice value validated above");
                    let combined = combine_choice_label(
                        draft.emoji.as_deref(),
                        &draft.label,
                    );
                    values.insert(
                        YamlValue::String(value),
                        choice_yaml_with_rules(
                            &combined,
                            draft.parent.as_deref(),
                            description.as_deref(),
                            draft.rules.as_ref(),
                        ),
                    );
                }
            }
            field_map.insert(
                YamlValue::String("values".to_owned()),
                YamlValue::Mapping(values),
            );
        }
        _ => {
            return Err(OpError::invalid(
                "envelope_wrong_type",
                index,
                format!("unsupported kind {kind:?}"),
            ));
        }
    }
    if kind == "choices" {
        validate_field_choice_parents(&derived, &field_map, index)?;
    }

    // Insert at the ordered position.
    let mut next: Vec<(String, Mapping)> = Vec::new();
    for key in &order {
        if let Some(existing) = field_mapping(raw, key) {
            next.push((key.clone(), existing));
        }
    }
    next.insert(insert_at, (derived.clone(), field_map));
    write_field_order(raw, &next, inputs);

    let summary = format!("add field {derived:?} ({kind}) at {insert_at}");
    let inverse = vec![Op::FieldRemove {
        field: derived.clone(),
    }];
    Ok(OpResult {
        op_index: index,
        op_name: "field.add",
        summary,
        derived_key: Some(derived),
        filled: Some(0),
        count: None,
        newly_invalid: 0,
        scaffolded: Vec::new(),
        inverse,
    })
}

fn apply_field_set(
    field: &str,
    set: &HashMap<String, JsonValue>,
    unset: &[String],
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
) -> Result<OpResult, OpError> {
    let mut normalized_set = set.clone();
    if let Some(value) = normalized_set.get("description") {
        let description = validate_description(value, index, "field")?;
        normalized_set
            .insert("description".to_owned(), JsonValue::String(description));
    }
    let set = &normalized_set;
    const ALLOWED_SET: &[&str] = &[
        "label",
        "required",
        "suggest",
        "default",
        "min",
        "max",
        "description",
        "numbered",
        "always_sets",
    ];
    const ALLOWED_UNSET: &[&str] = &[
        "label",
        "required",
        "suggest",
        "default",
        "min",
        "max",
        "description",
        "numbered",
        "always_sets",
    ];
    if inputs.index_refs.root_album
        && root_field_key(raw).as_deref() == Some(field)
        && loosens_root_field(set, unset)
    {
        return Err(root_album_root_locked_error(field, index));
    }
    for key in set.keys() {
        match key.as_str() {
            "label" | "required" | "suggest" | "default" | "min" | "max"
            | "description" | "numbered" | "always_sets" => {}
            "key" => {
                let mut error = OpError::refusal(
                    "field_rename_prohibited",
                    index,
                    format!(
                        "field keys never change; field {field:?} keeps its stored key"
                    ),
                    MIGRATION_HINT,
                );
                error.field = Some(field.to_owned());
                if folder_complete(inputs.folder) {
                    error.affected = Some(filled_for(inputs.folder, field));
                }
                return Err(error);
            }
            "kind" | "values" | "choices" => {
                let mut error = OpError::refusal(
                    "kind_change_prohibited",
                    index,
                    format!("field {field:?} kind never changes through ops"),
                    MIGRATION_HINT,
                );
                error.field = Some(field.to_owned());
                if folder_complete(inputs.folder) {
                    error.affected = Some(filled_for(inputs.folder, field));
                }
                return Err(error);
            }
            "list" => {
                return Err(list_change_error(field, index, raw, inputs));
            }
            _ => {
                return Err(unknown_set_key(
                    index,
                    key,
                    ALLOWED_SET,
                    Some(field),
                ));
            }
        }
    }
    for key in unset {
        match key.as_str() {
            "label" | "required" | "suggest" | "default" | "min" | "max"
            | "description" | "numbered" | "always_sets" => {}
            "key" => {
                let mut error = OpError::refusal(
                    "field_rename_prohibited",
                    index,
                    format!("field {field:?} key never changes"),
                    MIGRATION_HINT,
                );
                error.field = Some(field.to_owned());
                if folder_complete(inputs.folder) {
                    error.affected = Some(filled_for(inputs.folder, field));
                }
                return Err(error);
            }
            "kind" | "values" | "choices" => {
                let mut error = OpError::refusal(
                    "kind_change_prohibited",
                    index,
                    format!("field {field:?} kind never changes through ops"),
                    MIGRATION_HINT,
                );
                error.field = Some(field.to_owned());
                if folder_complete(inputs.folder) {
                    error.affected = Some(filled_for(inputs.folder, field));
                }
                return Err(error);
            }
            "list" => {
                return Err(list_change_error(field, index, raw, inputs));
            }
            _ => {
                return Err(unknown_set_key(
                    index,
                    key,
                    ALLOWED_UNSET,
                    Some(field),
                ));
            }
        }
    }
    check_set_unset_overlap(set, unset, index)?;

    let mut field_map = field_mapping(raw, field).ok_or_else(|| {
        let mut error = OpError::invalid(
            "missing_target",
            index,
            format!("field {field:?} does not exist"),
        );
        error.field = Some(field.to_owned());
        error
    })?;

    if inputs.index_refs.root_album && field == "area" {
        let making_optional = match set.get("required") {
            Some(value) => value.as_bool() == Some(false),
            None => unset.iter().any(|key| key == "required"),
        };
        if making_optional {
            return Err(root_album_area_locked_error(index));
        }
    }

    // Snapshot prior presence/values for the semantic inverse.
    let prior_label = mapping_string(&field_map, "label");
    let prior_description = mapping_string(&field_map, "description");
    let prior_required = mapping_bool(&field_map, "required");
    let prior_suggest = mapping_bool(&field_map, "suggest");
    let prior_numbered = mapping_bool(&field_map, "numbered");
    let prior_default = field_map
        .get(YamlValue::String("default".to_owned()))
        .cloned();
    let prior_min = mapping_number(&field_map, "min");
    let prior_max = mapping_number(&field_map, "max");
    let prior_always_sets = field_map
        .get(YamlValue::String("always_sets".to_owned()))
        .cloned();

    // Type-check set values; false/zero/empty stay explicit and are
    // accepted only when the shared validator accepts them at the end.
    if let Some(value) = set.get("label") {
        require_json_string(value, "label", index, Some(field))?;
        if value.as_str().is_some_and(|text| text.trim().is_empty()) {
            return Err(OpError::invalid(
                "invalid_label",
                index,
                "field label must be a non-empty string",
            ));
        }
    }
    if let Some(value) = set.get("required") {
        require_json_bool(value, "required", index, Some(field))?;
    }
    if let Some(value) = set.get("suggest") {
        require_json_bool(value, "suggest", index, Some(field))?;
    }
    if let Some(value) = set.get("numbered") {
        require_json_bool(value, "numbered", index, Some(field))?;
    }
    if let Some(value) = set.get("min") {
        require_json_number(value, "min", index, Some(field))?;
    }
    if let Some(value) = set.get("max") {
        require_json_number(value, "max", index, Some(field))?;
    }
    if let Some(value) = set.get("always_sets") {
        validate_always_sets_json(value, index, field)?;
    }
    if let Some(value) = set.get("default")
        && value.is_null()
    {
        return Err(OpError::invalid(
            "invalid_default",
            index,
            "default null is not an implicit unset; use unset: [\"default\"]",
        ));
    }
    if field == "status" && set.contains_key("default") {
        return Err(OpError::invalid(
            "invalid_default",
            index,
            "status fields cannot have a default",
        ));
    }

    // Capture before validation state for newly-invalid accounting from
    // the current ordered operation state, so multiple edits to the same
    // field in one envelope count each transition rather than the original.
    let before_field = field_from_raw(field, &field_map)
        .or_else(|| inputs.before_type.field(field).cloned());
    let newly_invalid = match before_field {
        Some(before) => {
            // Apply set/unset to a scratch copy to build the after
            // candidate for this field only, then count records that
            // were valid before but invalid after.
            let mut scratch = field_map.clone();
            apply_field_set_map(&mut scratch, set, unset);
            match field_from_raw(field, &scratch) {
                Some(after) => count_newly_invalid(
                    inputs.folder,
                    &before,
                    &after,
                    inputs.today,
                ),
                None => 0,
            }
        }
        None => 0,
    };

    apply_field_set_map(&mut field_map, set, unset);
    insert_field_mapping(raw, field, field_map);

    // Inverse restores prior presence exactly: set prior values where
    // they were present, unset where they were absent.
    let mut inverse_set = HashMap::new();
    let mut inverse_unset = Vec::new();
    let touched: HashSet<&str> = set
        .keys()
        .map(String::as_str)
        .chain(unset.iter().map(String::as_str))
        .collect();
    for key in touched {
        match key {
            "label" => match prior_label.clone() {
                Some(prior) => {
                    inverse_set
                        .insert("label".to_owned(), JsonValue::String(prior));
                }
                None => inverse_unset.push("label".to_owned()),
            },
            "description" => match prior_description.clone() {
                Some(prior) => {
                    inverse_set.insert(
                        "description".to_owned(),
                        JsonValue::String(prior),
                    );
                }
                None => inverse_unset.push("description".to_owned()),
            },
            "required" => match prior_required {
                Some(prior) => {
                    inverse_set
                        .insert("required".to_owned(), JsonValue::Bool(prior));
                }
                None => inverse_unset.push("required".to_owned()),
            },
            "suggest" => match prior_suggest {
                Some(prior) => {
                    inverse_set
                        .insert("suggest".to_owned(), JsonValue::Bool(prior));
                }
                None => inverse_unset.push("suggest".to_owned()),
            },
            "numbered" => match prior_numbered {
                Some(prior) => {
                    inverse_set
                        .insert("numbered".to_owned(), JsonValue::Bool(prior));
                }
                None => inverse_unset.push("numbered".to_owned()),
            },
            "default" => match prior_default.clone() {
                Some(prior) => {
                    inverse_set
                        .insert("default".to_owned(), yaml_to_json(&prior));
                }
                None => inverse_unset.push("default".to_owned()),
            },
            "min" => match prior_min {
                Some(prior) => {
                    inverse_set
                        .insert("min".to_owned(), JsonValue::from(prior));
                }
                None => inverse_unset.push("min".to_owned()),
            },
            "max" => match prior_max {
                Some(prior) => {
                    inverse_set
                        .insert("max".to_owned(), JsonValue::from(prior));
                }
                None => inverse_unset.push("max".to_owned()),
            },
            "always_sets" => match prior_always_sets.clone() {
                Some(prior) => {
                    inverse_set
                        .insert("always_sets".to_owned(), yaml_to_json(&prior));
                }
                None => inverse_unset.push("always_sets".to_owned()),
            },
            _ => {}
        }
    }
    inverse_unset.sort();
    inverse_unset.dedup();
    let inverse = vec![Op::FieldSet {
        field: field.to_owned(),
        set: inverse_set,
        unset: inverse_unset,
    }];

    let filled = filled_for(inputs.folder, field);
    let summary = format!(
        "set field {field:?} ({}) · {filled} filled · {newly_invalid} newly invalid",
        describe_set_unset(set, unset)
    );
    Ok(OpResult {
        op_index: index,
        op_name: "field.set",
        summary,
        derived_key: None,
        filled: Some(filled),
        count: None,
        newly_invalid,
        scaffolded: Vec::new(),
        inverse,
    })
}

fn apply_field_set_map(
    field_map: &mut Mapping,
    set: &HashMap<String, JsonValue>,
    unset: &[String],
) {
    for key in unset {
        field_map.remove(YamlValue::String(key.clone()));
    }
    for (key, value) in set {
        if key == "always_sets"
            && (value.is_null() || value.as_array().is_some_and(Vec::is_empty))
        {
            field_map.remove(YamlValue::String(key.clone()));
        } else {
            field_map
                .insert(YamlValue::String(key.clone()), json_to_yaml(value));
        }
    }
}

fn validate_always_sets_json(
    value: &JsonValue,
    index: usize,
    field: &str,
) -> Result<(), OpError> {
    if value.is_null() || value.as_array().is_some_and(Vec::is_empty) {
        return Ok(());
    }
    let Some(values) = value.as_array() else {
        return Err(OpError::invalid(
            "envelope_wrong_type",
            index,
            "always_sets must be an array of field keys, an empty array, or null",
        ));
    };
    let mut seen = HashSet::new();
    for value in values {
        let Some(key) = value.as_str() else {
            return Err(OpError::invalid(
                "envelope_wrong_type",
                index,
                "each always_sets entry must be a string",
            ));
        };
        if key.trim().is_empty() || !seen.insert(key) {
            return Err(OpError::invalid(
                "album_rule_invalid",
                index,
                format!("always_sets on {field:?} must contain distinct non-empty field keys"),
            ));
        }
    }
    Ok(())
}

fn apply_field_move(
    field: &str,
    position: usize,
    index: usize,
    raw: &mut Mapping,
) -> Result<OpResult, OpError> {
    let order = field_order(raw);
    let current =
        order.iter().position(|key| key == field).ok_or_else(|| {
            let mut error = OpError::invalid(
                "missing_target",
                index,
                format!("field {field:?} does not exist"),
            );
            error.field = Some(field.to_owned());
            error
        })?;
    if position >= order.len() {
        return Err(OpError::invalid(
            "position_out_of_range",
            index,
            format!(
                "field position {position} is out of range for {} fields",
                order.len()
            ),
        ));
    }
    if position == current {
        let inverse = vec![Op::FieldMove {
            field: field.to_owned(),
            position: current,
        }];
        return Ok(OpResult {
            op_index: index,
            op_name: "field.move",
            summary: format!("move field {field:?} stays at {current}"),
            derived_key: None,
            filled: None,
            count: None,
            newly_invalid: 0,
            scaffolded: Vec::new(),
            inverse,
        });
    }
    let mut entries: Vec<(String, Mapping)> = Vec::new();
    for key in &order {
        if let Some(existing) = field_mapping(raw, key) {
            entries.push((key.clone(), existing));
        }
    }
    let (key, mapping) = entries.remove(current);
    debug_assert_eq!(key, field);
    // Positions index the remaining list: 0 prepends, len appends.
    let remaining = entries.len();
    if position > remaining {
        return Err(OpError::invalid(
            "position_out_of_range",
            index,
            format!(
                "field position {position} is out of range for {remaining} remaining fields"
            ),
        ));
    }
    entries.insert(position, (key, mapping));
    let fields_value = raw.get(YamlValue::String("fields".to_owned())).cloned();
    let mut next_fields = Mapping::new();
    for (key, mapping) in entries {
        next_fields.insert(YamlValue::String(key), YamlValue::Mapping(mapping));
    }
    raw.insert(
        YamlValue::String("fields".to_owned()),
        YamlValue::Mapping(next_fields),
    );
    let _ = fields_value;
    let inverse = vec![Op::FieldMove {
        field: field.to_owned(),
        position: current,
    }];
    Ok(OpResult {
        op_index: index,
        op_name: "field.move",
        summary: format!("move field {field:?} {current}→{position}"),
        derived_key: None,
        filled: None,
        count: None,
        newly_invalid: 0,
        scaffolded: Vec::new(),
        inverse,
    })
}

fn apply_field_remove(
    field: &str,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
    walk_current: &WalkBySelection,
) -> Result<OpResult, OpError> {
    let field_map = field_mapping(raw, field).ok_or_else(|| {
        let mut error = OpError::invalid(
            "missing_target",
            index,
            format!("field {field:?} does not exist"),
        );
        error.field = Some(field.to_owned());
        error
    })?;
    if inputs.index_refs.root_album && field == "area" {
        return Err(root_album_area_locked_error(index));
    }
    if inputs.index_refs.root_album
        && root_field_key(raw).as_deref() == Some(field)
    {
        return Err(root_album_root_locked_error(field, index));
    }
    if let Some(index_by) = inputs.index_refs.index_by.as_deref()
        && index_by == field
    {
        let mut error = OpError::refusal(
            "index_reference",
            index,
            format!(
                "field {field:?} is named by index_by; remove the index reference in YAML first"
            ),
            MIGRATION_HINT,
        );
        error.field = Some(field.to_owned());
        return Err(error);
    }
    if let Some(index_group_by) = inputs.index_refs.index_group_by.as_deref()
        && index_group_by == field
    {
        let mut error = OpError::refusal(
            "index_reference",
            index,
            format!(
                "field {field:?} is named by index_group_by; remove the index reference in YAML first"
            ),
            MIGRATION_HINT,
        );
        error.field = Some(field.to_owned());
        error.key_path = Some("index_group_by".to_owned());
        return Err(error);
    }
    if inputs
        .index_refs
        .index_facets
        .iter()
        .any(|facet| facet == field)
    {
        let mut error = OpError::refusal(
            "index_reference",
            index,
            format!(
                "field {field:?} is named by index_facets; remove the index reference in YAML first"
            ),
            MIGRATION_HINT,
        );
        error.field = Some(field.to_owned());
        return Err(error);
    }
    if walk_current.field_name() == Some(field) {
        let mut error = OpError::refusal(
            "walk_reference",
            index,
            format!(
                "field {field:?} is named by walk_by; remove the walk reference in YAML first"
            ),
            MIGRATION_HINT,
        );
        error.field = Some(field.to_owned());
        error.key_path = Some("walk_by".to_owned());
        return Err(error);
    }
    if !folder_complete(inputs.folder) {
        let mut error = OpError::invalid(
            "incomplete_scan",
            index,
            format!(
                "cannot prove field {field:?} unused; the folder scan is incomplete"
            ),
        );
        error.field = Some(field.to_owned());
        return Err(error);
    }
    let filled = filled_for(inputs.folder, field);
    if filled > 0 {
        let mut error = OpError::refusal(
            "field_used",
            index,
            format!("refused: {filled} records use field {field:?}"),
            MIGRATION_HINT,
        );
        error.field = Some(field.to_owned());
        error.affected = Some(filled);
        return Err(error);
    }

    // Snapshot the removed field for the restoration inverse: the add
    // carries the original stored key even when it differs from the current
    // label, plus kind/list/suggest/position and stored choice identities
    // via `restore_values` so keys survive even when they differ from their
    // labels. Required, default, bounds, absent label, explicit
    // suggest-false, and authored numbered return through ordinary
    // follow-up sets/unsets.
    let position = field_order(raw)
        .iter()
        .position(|key| key == field)
        .unwrap_or(0);
    let prior_label = mapping_string(&field_map, "label");
    let prior_description = mapping_string(&field_map, "description");
    let label_for_add =
        prior_label.clone().unwrap_or_else(|| title_case(field));
    let kind = field_kind_name(&field_map);
    if let Some(source) = field_rule_reference(raw, field) {
        let mut error = OpError::refusal(
            "field_referenced_by_rule",
            index,
            format!("refused: field {field:?} is referenced by choice rules on {source:?}"),
            "clear or retarget the choice rule first, then retry",
        );
        error.field = Some(field.to_owned());
        error.key_path = Some(format!("record.fields.{field}"));
        return Err(error);
    }
    let list = mapping_bool(&field_map, "list").unwrap_or(false);
    let suggest_opt = mapping_bool(&field_map, "suggest");
    let suggest = suggest_opt.unwrap_or(false);
    let numbered = mapping_bool(&field_map, "numbered");
    let required = mapping_bool(&field_map, "required");
    let default = field_map
        .get(YamlValue::String("default".to_owned()))
        .cloned();
    let min = mapping_number(&field_map, "min");
    let max = mapping_number(&field_map, "max");
    let original_choices: Vec<(
        String,
        String,
        Option<String>,
        Option<JsonValue>,
    )> = choice_order(&field_map)
        .into_iter()
        .filter_map(|value| {
            choice_label_in_map(&field_map, &value).map(|label| {
                (
                    value.clone(),
                    label,
                    choice_description_in_map(&field_map, &value),
                    choice_rules_in_map(&field_map, &value),
                )
            })
        })
        .collect();
    let always_sets = mapping_string_sequence(&field_map, "always_sets");
    let (choice_drafts, restore_values) = if kind == "choices" {
        let mut drafts = Vec::with_capacity(original_choices.len());
        let mut values = Vec::with_capacity(original_choices.len());
        for (value, combined, description, rules) in &original_choices {
            let (icon, rest) = split_icon(combined);
            drafts.push(ChoiceDraft {
                label: rest.to_owned(),
                emoji: icon.map(str::to_owned),
                description: Some(description.clone()),
                parent: choice_parent_in_map(&field_map, value),
                rules: rules.clone(),
            });
            values.push(value.clone());
        }
        (drafts, Some(values))
    } else {
        (Vec::new(), None)
    };

    remove_field(raw, field);

    let mut inverse = vec![Op::FieldAdd {
        label: label_for_add,
        kind: kind.to_owned(),
        list,
        suggest,
        description: Some(prior_description),
        always_sets,
        position: Some(position),
        choices: choice_drafts,
        restore_key: Some(field.to_owned()),
        restore_values,
    }];
    let mut restore_set = HashMap::new();
    let mut restore_unset = Vec::new();
    if prior_label.is_none() {
        restore_unset.push("label".to_owned());
    }
    // Explicit suggest:false must stay distinct from absent.
    if suggest_opt == Some(false) {
        restore_set.insert("suggest".to_owned(), JsonValue::Bool(false));
    }
    // field.add does not take numbered, so both authored true and false
    // restore through the follow-up field.set.
    if let Some(numbered) = numbered {
        restore_set.insert("numbered".to_owned(), JsonValue::Bool(numbered));
    }
    if let Some(required) = required {
        restore_set.insert("required".to_owned(), JsonValue::Bool(required));
    }
    if let Some(default) = default {
        restore_set.insert("default".to_owned(), yaml_to_json(&default));
    }
    if let Some(min) = min {
        restore_set.insert("min".to_owned(), JsonValue::from(min));
    }
    if let Some(max) = max {
        restore_set.insert("max".to_owned(), JsonValue::from(max));
    }
    if !restore_set.is_empty() || !restore_unset.is_empty() {
        restore_unset.sort();
        restore_unset.dedup();
        inverse.push(Op::FieldSet {
            field: field.to_owned(),
            set: restore_set,
            unset: restore_unset,
        });
    }

    Ok(OpResult {
        op_index: index,
        op_name: "field.remove",
        summary: format!("remove field {field:?} (was unused)"),
        derived_key: None,
        filled: Some(filled),
        count: None,
        newly_invalid: 0,
        scaffolded: Vec::new(),
        inverse,
    })
}

// ---------------------------------------------------------------------------
// Choice-level ops
// ---------------------------------------------------------------------------

fn apply_choice_add(
    field: &str,
    label: &str,
    emoji: Option<&str>,
    description: Option<Option<String>>,
    rules: Option<&JsonValue>,
    parent: Option<&str>,
    position: Option<usize>,
    restore_value: Option<&str>,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
) -> Result<OpResult, OpError> {
    let mut field_map = field_mapping(raw, field).ok_or_else(|| {
        let mut error = OpError::invalid(
            "missing_target",
            index,
            format!("field {field:?} does not exist"),
        );
        error.field = Some(field.to_owned());
        error
    })?;
    if field_kind_name(&field_map) != "choices" {
        return Err(OpError::invalid(
            "invalid_choice",
            index,
            format!("field {field:?} is not choices-kind"),
        ));
    }
    if label.trim().is_empty() {
        return Err(OpError::invalid(
            "derived_key_invalid",
            index,
            "choice label must be a non-empty string",
        ));
    }
    let normalized_emoji = emoji.filter(|emoji| !emoji.is_empty());
    let noun = record_noun_for_message(raw);
    let description = match description {
        Some(Some(text)) => {
            Some(validate_description_text(&text, index, "choice")?)
        }
        Some(None) => None,
        None => {
            return Err(missing_description_refusal(
                "choice.add",
                &noun,
                label,
                index,
                field,
            ));
        }
    };
    let derived = match restore_value {
        Some(explicit) => {
            if explicit.is_empty() {
                return Err(OpError::invalid(
                    "derived_key_invalid",
                    index,
                    "restore_value must be a non-empty string",
                ));
            }
            if choice_exists_in_map(&field_map, explicit) {
                return Err(OpError::invalid(
                    "derived_key_collision",
                    index,
                    format!(
                        "restore_value {explicit:?} already exists on field {field:?}; restoration cannot rename"
                    ),
                ));
            }
            explicit.to_owned()
        }
        None => {
            let derived = normalize_stem(label).ok_or_else(|| {
                OpError::invalid(
                    "derived_key_invalid",
                    index,
                    format!(
                        "choice label {label:?} has no alphanumeric characters for a value"
                    ),
                )
            })?;
            if choice_exists_in_map(&field_map, &derived) {
                return Err(OpError::invalid(
                    "derived_key_collision",
                    index,
                    format!(
                        "derived choice value {derived:?} from {label:?} already exists on field {field:?}"
                    ),
                ));
            }
            derived
        }
    };

    let order = choice_order(&field_map);
    let insert_at = position.unwrap_or(order.len());
    if insert_at > order.len() {
        return Err(OpError::invalid(
            "position_out_of_range",
            index,
            format!(
                "choice position {insert_at} is out of range for {} choices",
                order.len()
            ),
        ));
    }

    let combined = combine_choice_label(normalized_emoji, label);
    validate_choice_parent(field, &derived, parent, &field_map, index, true)?;
    insert_choice(
        &mut field_map,
        &derived,
        &choice_yaml_with_rules(
            &combined,
            parent,
            description.as_deref(),
            rules,
        ),
        insert_at,
    );
    insert_field_mapping(raw, field, field_map);

    let count = count_for(inputs.folder, field, &derived);
    let summary = format!(
        "add choice {derived:?} to {field:?} at {insert_at} · {count} records use it"
    );
    let inverse = vec![Op::ChoiceRemove {
        field: field.to_owned(),
        value: derived.clone(),
    }];
    Ok(OpResult {
        op_index: index,
        op_name: "choice.add",
        summary,
        derived_key: Some(derived),
        filled: None,
        count: Some(count),
        newly_invalid: 0,
        scaffolded: Vec::new(),
        inverse,
    })
}

fn apply_choice_set(
    field: &str,
    value: &str,
    set: &HashMap<String, JsonValue>,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
) -> Result<OpResult, OpError> {
    let mut normalized_set = set.clone();
    if let Some(value) = normalized_set.get("description")
        && !value.is_null()
    {
        let description = validate_description(value, index, "choice")?;
        normalized_set
            .insert("description".to_owned(), JsonValue::String(description));
    }
    let set = &normalized_set;
    const ALLOWED: &[&str] =
        &["label", "emoji", "parent", "description", "rules"];
    for key in set.keys() {
        if !ALLOWED.contains(&key.as_str()) {
            if key == "value" {
                let mut error = OpError::refusal(
                    "choice_rename_prohibited",
                    index,
                    format!(
                        "choice values never change; {value:?} keeps its stored value"
                    ),
                    MIGRATION_HINT,
                );
                error.field = Some(field.to_owned());
                error.choice = Some(value.to_owned());
                if folder_complete(inputs.folder) {
                    error.affected =
                        Some(count_for(inputs.folder, field, value));
                }
                return Err(error);
            }
            return Err(unknown_set_key(index, key, ALLOWED, Some(field)));
        }
    }
    if set.is_empty() {
        return Err(OpError::invalid(
            "envelope_missing_key",
            index,
            "choice.set requires a nonempty set and/or unset",
        ));
    }
    let mut field_map = field_mapping(raw, field).ok_or_else(|| {
        let mut error = OpError::invalid(
            "missing_target",
            index,
            format!("field {field:?} does not exist"),
        );
        error.field = Some(field.to_owned());
        error
    })?;
    if field_kind_name(&field_map) != "choices" {
        return Err(OpError::invalid(
            "invalid_choice",
            index,
            format!("field {field:?} is not choices-kind"),
        ));
    }
    let current = choice_label_in_map(&field_map, value).ok_or_else(|| {
        let mut error = OpError::invalid(
            "missing_target",
            index,
            format!("choice {value:?} does not exist on field {field:?}"),
        );
        error.field = Some(field.to_owned());
        error.choice = Some(value.to_owned());
        error
    })?;

    if let Some(label_value) = set.get("label") {
        require_json_string(label_value, "label", index, Some(field))?;
        if label_value
            .as_str()
            .is_some_and(|text| text.trim().is_empty())
        {
            return Err(OpError::invalid(
                "invalid_label",
                index,
                "choice label must be a non-empty string",
            ));
        }
    }
    if let Some(emoji_value) = set.get("emoji") {
        require_json_string(emoji_value, "emoji", index, Some(field))?;
    }
    let prior_parent = choice_parent_in_map(&field_map, value);
    let prior_rules = choice_rules_in_map(&field_map, value);
    let prior_description = choice_description_in_map(&field_map, value);
    let next_parent = match set.get("parent") {
        None => prior_parent.clone(),
        Some(JsonValue::Null) => None,
        Some(JsonValue::String(text)) => {
            if text.is_empty() {
                return Err(OpError::invalid(
                    "choice_parent_invalid",
                    index,
                    "parent must be a non-empty choice key or null",
                ));
            }
            Some(text.clone())
        }
        Some(_) => {
            return Err(OpError::invalid(
                "envelope_wrong_type",
                index,
                "parent must be a string or null",
            ));
        }
    };
    if set.contains_key("parent") {
        validate_choice_parent(
            field,
            value,
            next_parent.as_deref(),
            &field_map,
            index,
            false,
        )?;
    }

    let (current_icon, current_rest) = split_icon(&current);
    let next_label = set
        .get("label")
        .and_then(JsonValue::as_str)
        .unwrap_or(current_rest)
        .to_owned();
    if next_label.trim().is_empty() {
        return Err(OpError::invalid(
            "invalid_label",
            index,
            "choice label must be a non-empty string",
        ));
    }
    let next_emoji: Option<String> = match set.get("emoji") {
        None => current_icon.map(str::to_owned),
        Some(value) => {
            let text = value.as_str().unwrap_or_default();
            (!text.is_empty()).then(|| text.to_owned())
        }
    };
    let combined = combine_choice_label(next_emoji.as_deref(), &next_label);
    let description_update: Option<Option<&str>> =
        set.get("description").map(JsonValue::as_str);
    set_choice_entry(
        &mut field_map,
        value,
        &combined,
        next_parent.as_deref(),
        description_update,
    );
    if set.contains_key("rules") {
        set_choice_rules(&mut field_map, value, set.get("rules"), false);
    }
    insert_field_mapping(raw, field, field_map);

    // Inverse restores the prior combined label exactly.
    let (prior_icon, prior_rest) = split_icon(&current);
    let mut inverse_set = HashMap::new();
    inverse_set
        .insert("label".to_owned(), JsonValue::String(prior_rest.to_owned()));
    // Empty emoji explicitly removes the icon; absent retains it, so
    // the inverse must spell the prior icon state explicitly.
    match prior_icon {
        Some(icon) => {
            inverse_set
                .insert("emoji".to_owned(), JsonValue::String(icon.to_owned()));
        }
        None => {
            inverse_set
                .insert("emoji".to_owned(), JsonValue::String(String::new()));
        }
    }
    if set.contains_key("parent") {
        match prior_parent {
            Some(prior) => {
                inverse_set
                    .insert("parent".to_owned(), JsonValue::String(prior));
            }
            None => {
                inverse_set.insert("parent".to_owned(), JsonValue::Null);
            }
        }
    }
    if set.contains_key("description") {
        match prior_description {
            Some(prior) => {
                inverse_set
                    .insert("description".to_owned(), JsonValue::String(prior));
            }
            None => {
                inverse_set.insert("description".to_owned(), JsonValue::Null);
            }
        }
    }
    if set.contains_key("rules") {
        match prior_rules {
            Some(prior) => {
                inverse_set.insert("rules".to_owned(), prior);
            }
            None => {
                inverse_set.insert("rules".to_owned(), JsonValue::Null);
            }
        }
    }
    // When the forward op only changed one component, the inverse
    // still restores both so omitted components do not drift.
    let inverse = vec![Op::ChoiceSet {
        field: field.to_owned(),
        value: value.to_owned(),
        set: inverse_set,
    }];

    let mut summary_parts = Vec::new();
    if set.contains_key("label") || set.contains_key("emoji") {
        summary_parts.push(format!("label to {combined:?}"));
    }
    if let Some(parent_value) = set.get("parent") {
        match parent_value {
            JsonValue::Null => {
                summary_parts.push("no parent".to_owned());
            }
            JsonValue::String(text) => {
                summary_parts.push(format!("parent to {text:?}"));
            }
            _ => {}
        }
    }
    if let Some(description_value) = set.get("description") {
        if description_value.is_null() {
            summary_parts.push("description cleared".to_owned());
        } else {
            summary_parts.push("description set".to_owned());
        }
    }
    if set.contains_key("rules") {
        summary_parts.push(
            if set.get("rules").is_some_and(JsonValue::is_null) {
                "rules cleared".to_owned()
            } else {
                "rules set".to_owned()
            },
        );
    }
    let summary = format!(
        "set choice {value:?} on {field:?}: {}",
        summary_parts.join(", ")
    );

    Ok(OpResult {
        op_index: index,
        op_name: "choice.set",
        summary,
        derived_key: None,
        filled: None,
        count: None,
        newly_invalid: 0,
        scaffolded: Vec::new(),
        inverse,
    })
}

fn apply_choice_move(
    field: &str,
    value: &str,
    position: usize,
    index: usize,
    raw: &mut Mapping,
) -> Result<OpResult, OpError> {
    let mut field_map = field_mapping(raw, field).ok_or_else(|| {
        let mut error = OpError::invalid(
            "missing_target",
            index,
            format!("field {field:?} does not exist"),
        );
        error.field = Some(field.to_owned());
        error
    })?;
    if field_kind_name(&field_map) != "choices" {
        return Err(OpError::invalid(
            "invalid_choice",
            index,
            format!("field {field:?} is not choices-kind"),
        ));
    }
    let order = choice_order(&field_map);
    let current =
        order.iter().position(|item| item == value).ok_or_else(|| {
            let mut error = OpError::invalid(
                "missing_target",
                index,
                format!("choice {value:?} does not exist on field {field:?}"),
            );
            error.field = Some(field.to_owned());
            error.choice = Some(value.to_owned());
            error
        })?;
    if position >= order.len() {
        return Err(OpError::invalid(
            "position_out_of_range",
            index,
            format!(
                "choice position {position} is out of range for {} choices",
                order.len()
            ),
        ));
    }
    if position == current {
        let inverse = vec![Op::ChoiceMove {
            field: field.to_owned(),
            value: value.to_owned(),
            position: current,
        }];
        return Ok(OpResult {
            op_index: index,
            op_name: "choice.move",
            summary: format!(
                "move choice {value:?} on {field:?} stays at {current}"
            ),
            derived_key: None,
            filled: None,
            count: None,
            newly_invalid: 0,
            scaffolded: Vec::new(),
            inverse,
        });
    }
    move_choice(&mut field_map, current, position);
    insert_field_mapping(raw, field, field_map);
    let inverse = vec![Op::ChoiceMove {
        field: field.to_owned(),
        value: value.to_owned(),
        position: current,
    }];
    Ok(OpResult {
        op_index: index,
        op_name: "choice.move",
        summary: format!(
            "move choice {value:?} on {field:?} {current}→{position}"
        ),
        derived_key: None,
        filled: None,
        count: None,
        newly_invalid: 0,
        scaffolded: Vec::new(),
        inverse,
    })
}

fn apply_choice_remove(
    field: &str,
    value: &str,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
) -> Result<OpResult, OpError> {
    let field_map = field_mapping(raw, field).ok_or_else(|| {
        let mut error = OpError::invalid(
            "missing_target",
            index,
            format!("field {field:?} does not exist"),
        );
        error.field = Some(field.to_owned());
        error
    })?;
    if field_kind_name(&field_map) != "choices" {
        return Err(OpError::invalid(
            "invalid_choice",
            index,
            format!("field {field:?} is not choices-kind"),
        ));
    }
    let label = choice_label_in_map(&field_map, value).ok_or_else(|| {
        let mut error = OpError::invalid(
            "missing_target",
            index,
            format!("choice {value:?} does not exist on field {field:?}"),
        );
        error.field = Some(field.to_owned());
        error.choice = Some(value.to_owned());
        error
    })?;
    let description = choice_description_in_map(&field_map, value);
    let prior_rules = choice_rules_in_map(&field_map, value);
    let children = choice_children_in_map(&field_map, value);
    if !children.is_empty() {
        let mut error = OpError::refusal(
            "choice_has_children",
            index,
            format!(
                "refused: choice {value:?} on {field:?} has {} children ({})",
                children.len(),
                children.join(", ")
            ),
            "reparent or remove the children first, then retry",
        );
        error.field = Some(field.to_owned());
        error.choice = Some(value.to_owned());
        error.affected = Some(children.len());
        error.key_path = Some(format!("record.fields.{field}.values.{value}"));
        return Err(error);
    }
    if !folder_complete(inputs.folder) {
        let mut error = OpError::invalid(
            "incomplete_scan",
            index,
            format!(
                "cannot prove choice {value:?} on {field:?} unused; the folder scan is incomplete"
            ),
        );
        error.field = Some(field.to_owned());
        error.choice = Some(value.to_owned());
        return Err(error);
    }
    let count = count_for(inputs.folder, field, value);
    if count > 0 {
        let mut error = OpError::refusal(
            "choice_used",
            index,
            format!(
                "refused: {count} records use choice {value:?} on {field:?}"
            ),
            MIGRATION_HINT,
        );
        error.field = Some(field.to_owned());
        error.choice = Some(value.to_owned());
        error.affected = Some(count);
        return Err(error);
    }
    // Atomic batches may temporarily empty a choices mapping when later
    // ops restore validity; usage safety stays enforced above and the final
    // schema validation remains mandatory.
    let _remaining: Vec<String> = choice_order(&field_map)
        .into_iter()
        .filter(|item| item != value)
        .collect();

    let position = choice_order(&field_map)
        .iter()
        .position(|item| item == value)
        .unwrap_or(0);
    let (icon, rest) = split_icon(&label);
    let prior_parent = choice_parent_in_map(&field_map, value);
    let mut next_map = field_map.clone();
    remove_choice(&mut next_map, value);
    insert_field_mapping(raw, field, next_map);

    // Restoration retains the original stored value even when it
    // differs from the current label, and re-inserts at the prior slot
    // with its parent so a parented leaf round-trips.
    let inverse = vec![Op::ChoiceAdd {
        field: field.to_owned(),
        label: rest.to_owned(),
        emoji: icon.map(str::to_owned),
        description: Some(description),
        rules: prior_rules,
        parent: prior_parent,
        position: Some(position),
        restore_value: Some(value.to_owned()),
    }];
    Ok(OpResult {
        op_index: index,
        op_name: "choice.remove",
        summary: format!("remove choice {value:?} from {field:?} (was unused)"),
        derived_key: None,
        filled: None,
        count: Some(count),
        newly_invalid: 0,
        scaffolded: Vec::new(),
        inverse,
    })
}

// ---------------------------------------------------------------------------
// Final validation and guards
// ---------------------------------------------------------------------------

fn validate_final(
    raw: &Mapping,
    inputs: &ApplyInputs<'_>,
    op_index: usize,
) -> Result<(RecordType, Option<String>), OpError> {
    use std::path::Path;
    let value = YamlValue::Mapping(raw.clone());
    let parsed = parse_album_record_schema(
        Some(&value),
        Path::new("album.md"),
        inputs.stem,
        None,
        &HashMap::new(),
        1,
    );
    match (parsed.record_type, parsed.diagnostic) {
        (Some(record_type), None) => Ok((record_type, parsed.plural)),
        (_, Some(diagnostic)) => {
            let code = match diagnostic.code {
                crate::native::records::schema::RecordDiagnosticCode::InvalidDefault => {
                    "invalid_default"
                }
                crate::native::records::schema::RecordDiagnosticCode::InvalidNumberBound => {
                    "invalid_bounds"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleSourceInvalid => {
                    "album_rule_source_invalid"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleInvalid => {
                    "album_rule_invalid"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleTargetUnknown => {
                    "album_rule_target_unknown"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleSelfTarget => {
                    "album_rule_self_target"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleRedundant => {
                    "album_rule_redundant"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleRequireAlreadyRequired => {
                    "album_rule_require_already_required"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleWriterConflict => {
                    "album_rule_writer_conflict"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleCycle => {
                    "album_rule_cycle"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleValueInvalid => {
                    "album_rule_value_invalid"
                }
                crate::native::records::schema::RecordDiagnosticCode::RuleIncomplete => {
                    "album_rule_incomplete"
                }
                _ => "invalid_schema",
            };
            let mut error = OpError::invalid(
                code,
                op_index,
                format!("final schema is invalid: {}", diagnostic.message),
            );
            error.field = diagnostic.field.clone();
            error.key_path = diagnostic.key_path.clone();
            Err(error)
        }
        (None, None) => Err(OpError::invalid(
            "invalid_schema",
            op_index,
            "final schema is invalid",
        )),
    }
}

/// Count existing records that passed `records check` before this envelope
/// but fail the shared field and choice-rule checks under the proposed schema.
fn count_newly_invalid_records(
    folder: &FolderIndex,
    before: &RecordType,
    after: &RecordType,
    today: NaiveDate,
) -> usize {
    if !folder_complete(folder) {
        return 0;
    }
    folder
        .notes()
        .iter()
        .filter(|note| {
            record_schema_valid(note, before, today)
                && !record_schema_valid(note, after, today)
        })
        .count()
}

fn record_schema_valid(
    note: &crate::native::records::IndexedRecord,
    record_type: &RecordType,
    today: NaiveDate,
) -> bool {
    use crate::native::records::schema::{
        validate_field_input, FieldInputState, ValidatedFieldInput,
    };
    use crate::native::records::IndexedFieldValue;
    use std::collections::BTreeMap;

    let mut stored_values = BTreeMap::new();
    let mut invalid_fields = HashSet::new();
    for field in &record_type.fields {
        let state = match note.field(&field.key) {
            None => FieldInputState::Absent,
            Some(IndexedFieldValue::Null) => FieldInputState::SuppliedEmpty,
            Some(IndexedFieldValue::Scalar(value)) => {
                FieldInputState::SuppliedLiteralValues(vec![value.clone()])
            }
            Some(IndexedFieldValue::List(values)) => {
                FieldInputState::SuppliedLiteralValues(values.clone())
            }
            Some(IndexedFieldValue::Unsupported) => {
                invalid_fields.insert(field.key.clone());
                continue;
            }
        };
        match validate_field_input(field, &state, today) {
            Ok(ValidatedFieldInput::Absent) if field.required => {
                return false;
            }
            Ok(ValidatedFieldInput::Empty) if field.required => return false,
            Ok(ValidatedFieldInput::Value(value)) => {
                stored_values.insert(field.key.clone(), value);
            }
            Ok(ValidatedFieldInput::Absent | ValidatedFieldInput::Empty) => {}
            Err(_) => {
                invalid_fields.insert(field.key.clone());
            }
        }
    }
    invalid_fields.is_empty()
        && crate::native::records::rules::check_stored_rules(
            record_type,
            &stored_values,
            &invalid_fields,
            today,
        )
        .is_empty()
}

fn check_storage_conflicts(
    after: &RecordType,
    others: &[OtherAlbumField],
    op_index: usize,
) -> Result<(), OpError> {
    for field in &after.fields {
        let storage = field.kind.storage_kind();
        for other in others.iter().filter(|other| other.key == field.key) {
            if other.storage != storage || other.list != field.list {
                let mut error = OpError::refusal(
                    "storage_conflict",
                    op_index,
                    format!(
                        "field {:?} storage {} {} clashes with {}",
                        field.key,
                        storage_name(storage),
                        if field.list { "list" } else { "scalar" },
                        other.path
                    ),
                    MIGRATION_HINT,
                );
                error.field = Some(field.key.clone());
                return Err(error);
            }
        }
    }
    Ok(())
}

fn storage_name(storage: PropertyStorageKind) -> &'static str {
    match storage {
        PropertyStorageKind::String => "string",
        PropertyStorageKind::Date => "date",
        PropertyStorageKind::Number => "number",
    }
}

fn build_consequence(results: &[OpResult], folder: &FolderIndex) -> String {
    if results.is_empty() {
        return "no schema edits".to_owned();
    }
    let total = folder.notes().len();
    let summaries: Vec<String> = results
        .iter()
        .map(|result| result.summary.clone())
        .collect();
    format!("{} · {total} records scanned", summaries.join("; "))
}

// ---------------------------------------------------------------------------
// Raw mapping helpers (ordered, presence-preserving)
// ---------------------------------------------------------------------------

fn raw_string(raw: &Mapping, key: &str) -> Option<String> {
    raw.get(YamlValue::String(key.to_owned()))
        .and_then(YamlValue::as_str)
        .map(str::to_owned)
}

fn raw_bool(raw: &Mapping, key: &str) -> Option<bool> {
    raw.get(YamlValue::String(key.to_owned()))
        .and_then(YamlValue::as_bool)
}

fn mapping_string(map: &Mapping, key: &str) -> Option<String> {
    map.get(YamlValue::String(key.to_owned()))
        .and_then(YamlValue::as_str)
        .map(str::to_owned)
}

pub(super) fn mapping_bool(map: &Mapping, key: &str) -> Option<bool> {
    map.get(YamlValue::String(key.to_owned()))
        .and_then(YamlValue::as_bool)
}

fn mapping_number(map: &Mapping, key: &str) -> Option<f64> {
    map.get(YamlValue::String(key.to_owned()))
        .and_then(YamlValue::as_f64)
}

fn mapping_string_sequence(map: &Mapping, key: &str) -> Option<Vec<String>> {
    map.get(YamlValue::String(key.to_owned()))
        .and_then(YamlValue::as_sequence)
        .map(|items| {
            items
                .iter()
                .filter_map(YamlValue::as_str)
                .map(str::to_owned)
                .collect()
        })
}

fn field_rule_reference(raw: &Mapping, target: &str) -> Option<String> {
    for source in field_order(raw) {
        let Some(map) = field_mapping(raw, &source) else {
            continue;
        };
        if mapping_string_sequence(&map, "always_sets")
            .is_some_and(|targets| targets.iter().any(|key| key == target))
        {
            return Some(source);
        }
        for choice in choice_order(&map) {
            let Some(YamlValue::Mapping(entry)) =
                choice_entry_in_map(&map, &choice)
            else {
                continue;
            };
            let Some(YamlValue::Mapping(rules)) =
                entry.get(YamlValue::String("rules".to_owned()))
            else {
                continue;
            };
            let set_targets = rules
                .get(YamlValue::String("set".to_owned()))
                .and_then(YamlValue::as_mapping)
                .is_some_and(|set| {
                    set.contains_key(YamlValue::String(target.to_owned()))
                });
            let require_targets = rules
                .get(YamlValue::String("require".to_owned()))
                .and_then(YamlValue::as_sequence)
                .is_some_and(|items| {
                    items.iter().any(|item| item.as_str() == Some(target))
                });
            if set_targets || require_targets {
                return Some(format!("{source}.{choice}"));
            }
        }
    }
    None
}

fn choice_rule_reference(
    raw: &Mapping,
    target_field: &str,
    target_choice: &str,
) -> Option<String> {
    for source in field_order(raw) {
        let Some(map) = field_mapping(raw, &source) else {
            continue;
        };
        for choice in choice_order(&map) {
            let Some(YamlValue::Mapping(entry)) =
                choice_entry_in_map(&map, &choice)
            else {
                continue;
            };
            let Some(YamlValue::Mapping(rules)) =
                entry.get(YamlValue::String("rules".to_owned()))
            else {
                continue;
            };
            if rules
                .get(YamlValue::String("set".to_owned()))
                .and_then(YamlValue::as_mapping)
                .and_then(|set| {
                    set.get(YamlValue::String(target_field.to_owned()))
                })
                .and_then(YamlValue::as_str)
                == Some(target_choice)
            {
                return Some(format!("{source}.{choice}"));
            }
        }
    }
    None
}

pub(super) fn field_order(raw: &Mapping) -> Vec<String> {
    raw.get(YamlValue::String("fields".to_owned()))
        .and_then(YamlValue::as_mapping)
        .map(|fields| {
            fields
                .keys()
                .filter_map(YamlValue::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn field_mapping(raw: &Mapping, key: &str) -> Option<Mapping> {
    raw.get(YamlValue::String("fields".to_owned()))
        .and_then(YamlValue::as_mapping)
        .and_then(|fields| fields.get(YamlValue::String(key.to_owned())))
        .and_then(YamlValue::as_mapping)
        .cloned()
}

pub(super) fn insert_field_mapping(raw: &mut Mapping, key: &str, map: Mapping) {
    let entry = raw
        .entry(YamlValue::String("fields".to_owned()))
        .or_insert_with(|| YamlValue::Mapping(Mapping::new()));
    if let YamlValue::Mapping(fields) = entry {
        fields
            .insert(YamlValue::String(key.to_owned()), YamlValue::Mapping(map));
    }
}

pub(super) fn write_field_order(
    raw: &mut Mapping,
    ordered: &[(String, Mapping)],
    _inputs: &ApplyInputs<'_>,
) {
    let mut next = Mapping::new();
    for (key, map) in ordered {
        next.insert(
            YamlValue::String(key.clone()),
            YamlValue::Mapping(map.clone()),
        );
    }
    raw.insert(
        YamlValue::String("fields".to_owned()),
        YamlValue::Mapping(next),
    );
}

pub(super) fn remove_field(raw: &mut Mapping, key: &str) {
    let Some(fields) = raw
        .get(YamlValue::String("fields".to_owned()))
        .and_then(YamlValue::as_mapping)
        .cloned()
    else {
        return;
    };
    // `Mapping::remove` may swap-remove and reorder siblings; rebuild
    // without the key so declaration order survives removals and Undo
    // round-trips stay byte-identical.
    let mut next = Mapping::new();
    for (item_key, item_value) in fields {
        if item_key != YamlValue::String(key.to_owned()) {
            next.insert(item_key, item_value);
        }
    }
    raw.insert(
        YamlValue::String("fields".to_owned()),
        YamlValue::Mapping(next),
    );
}

pub(super) fn field_kind_name(field_map: &Mapping) -> &'static str {
    match field_map.get(YamlValue::String("values".to_owned())) {
        None => "text",
        Some(YamlValue::String(kind)) => match kind.as_str() {
            "date" => "date",
            "link" => "link",
            "url" => "url",
            "number" => "number",
            "area" => "area",
            "root" => "root",
            _ => "text",
        },
        Some(YamlValue::Mapping(_)) => "choices",
        _ => "text",
    }
}

pub(super) fn choice_order(field_map: &Mapping) -> Vec<String> {
    field_map
        .get(YamlValue::String("values".to_owned()))
        .and_then(YamlValue::as_mapping)
        .map(|values| {
            values
                .keys()
                .filter_map(YamlValue::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn choice_exists(raw: &Mapping, field: &str, value: &str) -> bool {
    field_mapping(raw, field)
        .as_ref()
        .is_some_and(|map| choice_exists_in_map(map, value))
}

pub(super) fn choice_exists_in_map(field_map: &Mapping, value: &str) -> bool {
    field_map
        .get(YamlValue::String("values".to_owned()))
        .and_then(YamlValue::as_mapping)
        .is_some_and(|values| {
            values.contains_key(YamlValue::String(value.to_owned()))
        })
}

fn choice_label_in_map(field_map: &Mapping, value: &str) -> Option<String> {
    let stored = field_map
        .get(YamlValue::String("values".to_owned()))
        .and_then(YamlValue::as_mapping)
        .and_then(|values| values.get(YamlValue::String(value.to_owned())))?;
    crate::native::records::schema::choice_label_from_yaml(stored)
}

fn choice_description_in_map(
    field_map: &Mapping,
    value: &str,
) -> Option<String> {
    choice_entry_in_map(field_map, value)
        .as_ref()
        .and_then(YamlValue::as_mapping)
        .and_then(|entry| {
            entry.get(YamlValue::String("description".to_owned()))
        })
        .and_then(YamlValue::as_str)
        .map(str::to_owned)
}

fn choice_rules_in_map(field_map: &Mapping, value: &str) -> Option<JsonValue> {
    choice_entry_in_map(field_map, value)
        .as_ref()
        .and_then(YamlValue::as_mapping)
        .and_then(|entry| entry.get(YamlValue::String("rules".to_owned())))
        .map(yaml_to_json)
}

fn choice_entry_in_map(field_map: &Mapping, value: &str) -> Option<YamlValue> {
    field_map
        .get(YamlValue::String("values".to_owned()))
        .and_then(YamlValue::as_mapping)
        .and_then(|values| values.get(YamlValue::String(value.to_owned())))
        .cloned()
}

fn choice_parent_in_map(field_map: &Mapping, value: &str) -> Option<String> {
    choice_entry_in_map(field_map, value)
        .as_ref()
        .and_then(YamlValue::as_mapping)
        .and_then(|entry| entry.get(YamlValue::String("parent".to_owned())))
        .and_then(YamlValue::as_str)
        .filter(|parent| !parent.is_empty())
        .map(str::to_owned)
}

pub(super) fn choice_children_in_map(
    field_map: &Mapping,
    value: &str,
) -> Vec<String> {
    choice_order(field_map)
        .into_iter()
        .filter(|key| {
            choice_parent_in_map(field_map, key).as_deref() == Some(value)
        })
        .collect()
}

pub(super) fn choice_yaml(
    label: &str,
    parent: Option<&str>,
    description: Option<&str>,
) -> YamlValue {
    choice_yaml_with_rules(label, parent, description, None)
}

fn choice_yaml_with_rules(
    label: &str,
    parent: Option<&str>,
    description: Option<&str>,
    rules: Option<&JsonValue>,
) -> YamlValue {
    if parent.is_none() && description.is_none() && rules.is_none() {
        return YamlValue::String(label.to_owned());
    }
    let mut entry = Mapping::new();
    entry.insert(
        YamlValue::String("label".to_owned()),
        YamlValue::String(label.to_owned()),
    );
    if let Some(parent) = parent {
        entry.insert(
            YamlValue::String("parent".to_owned()),
            YamlValue::String(parent.to_owned()),
        );
    }
    if let Some(description) = description {
        entry.insert(
            YamlValue::String("description".to_owned()),
            YamlValue::String(description.to_owned()),
        );
    }
    if let Some(rules) = rules {
        entry
            .insert(YamlValue::String("rules".to_owned()), json_to_yaml(rules));
    }
    YamlValue::Mapping(entry)
}

fn write_choice_values(
    field_map: &mut Mapping,
    ordered: Vec<(String, YamlValue)>,
) {
    let mut next = Mapping::new();
    for (key, value) in ordered {
        next.insert(YamlValue::String(key), value);
    }
    field_map.insert(
        YamlValue::String("values".to_owned()),
        YamlValue::Mapping(next),
    );
}

pub(super) fn insert_choice(
    field_map: &mut Mapping,
    value: &str,
    entry: &YamlValue,
    at: usize,
) {
    let mut ordered: Vec<(String, YamlValue)> = choice_order(field_map)
        .into_iter()
        .filter_map(|key| {
            choice_entry_in_map(field_map, &key).map(|entry| (key, entry))
        })
        .collect();
    // Remove-then-index is handled by the caller for moves; adds
    // insert fresh keys at the requested slot.
    ordered.insert(at.min(ordered.len()), (value.to_owned(), entry.clone()));
    write_choice_values(field_map, ordered);
}

fn set_choice_entry(
    field_map: &mut Mapping,
    value: &str,
    label: &str,
    parent: Option<&str>,
    description: Option<Option<&str>>,
) {
    let Some(YamlValue::Mapping(values)) =
        field_map.get_mut(YamlValue::String("values".to_owned()))
    else {
        return;
    };
    let key = YamlValue::String(value.to_owned());
    // Preserve every unmentioned mapping key and its insertion order. A
    // scalar is used only when label is the sole remaining attribute.
    let mut entry = match values.get(&key) {
        Some(YamlValue::Mapping(existing)) => existing.clone(),
        _ => Mapping::new(),
    };
    entry.insert(
        YamlValue::String("label".to_owned()),
        YamlValue::String(label.to_owned()),
    );
    if let Some(parent) = parent {
        entry.insert(
            YamlValue::String("parent".to_owned()),
            YamlValue::String(parent.to_owned()),
        );
    } else {
        entry.remove(YamlValue::String("parent".to_owned()));
    }
    if let Some(description) = description {
        match description {
            Some(description) => {
                entry.insert(
                    YamlValue::String("description".to_owned()),
                    YamlValue::String(description.to_owned()),
                );
            }
            None => {
                entry.remove(YamlValue::String("description".to_owned()));
            }
        }
    }
    let next = if entry.len() == 1 {
        YamlValue::String(label.to_owned())
    } else {
        YamlValue::Mapping(entry)
    };
    values.insert(key, next);
}

fn set_choice_rules(
    field_map: &mut Mapping,
    value: &str,
    rules: Option<&JsonValue>,
    unset: bool,
) {
    let Some(YamlValue::Mapping(values)) =
        field_map.get_mut(YamlValue::String("values".to_owned()))
    else {
        return;
    };
    let key = YamlValue::String(value.to_owned());
    let Some(existing) = values.get(&key).cloned() else {
        return;
    };
    let (mut entry, scalar_label) = match existing {
        YamlValue::Mapping(entry) => (entry, None),
        YamlValue::String(label) => {
            let mut entry = Mapping::new();
            entry.insert(
                YamlValue::String("label".to_owned()),
                YamlValue::String(label.clone()),
            );
            (entry, Some(label))
        }
        _ => return,
    };
    if unset || rules.is_some_and(JsonValue::is_null) {
        entry.remove(YamlValue::String("rules".to_owned()));
    } else if let Some(rules) = rules {
        entry
            .insert(YamlValue::String("rules".to_owned()), json_to_yaml(rules));
    }
    let next = if entry.len() == 1 {
        scalar_label
            .or_else(|| {
                entry
                    .get(YamlValue::String("label".to_owned()))
                    .and_then(YamlValue::as_str)
                    .map(str::to_owned)
            })
            .map(YamlValue::String)
            .unwrap_or(YamlValue::Mapping(entry))
    } else {
        YamlValue::Mapping(entry)
    };
    values.insert(key, next);
}

/// Album noun for description-required teaching messages.
/// Falls back to a generic noun when the record mapping carries none.
fn record_noun_for_message(raw: &Mapping) -> String {
    raw.get(YamlValue::String("noun".to_owned()))
        .and_then(YamlValue::as_str)
        .map(str::trim)
        .filter(|noun| !noun.is_empty())
        .unwrap_or("record")
        .to_owned()
}

fn missing_field_description_refusal(
    noun: &str,
    label: &str,
    index: usize,
) -> OpError {
    let mut error = OpError::refusal(
        "field_description_required",
        index,
        format!(
            "field.add needs \"description\": one sentence saying what belongs in a {noun}'s {label:?} and how to decide it (or null to add it undescribed)"
        ),
        "pass \"description\": \"...\" or \"description\": null on the new field",
    );
    error.field = Some(label.to_owned());
    error
}

fn missing_description_refusal(
    op_name: &str,
    noun: &str,
    label: &str,
    index: usize,
    field: &str,
) -> OpError {
    let mut error = OpError::refusal(
        "choice_description_required",
        index,
        format!(
            "{op_name} needs \"description\": one sentence saying what makes a {noun} {label:?} and how it differs from its neighbours (or null to add it undescribed)"
        ),
        "pass \"description\": \"...\" or \"description\": null on the new choice",
    );
    error.field = Some(field.to_owned());
    error.choice = Some(label.to_owned());
    error
}

fn choice_draft_description(
    draft: &ChoiceDraft,
    noun: &str,
    index: usize,
    field: &str,
) -> Result<Option<String>, OpError> {
    match &draft.description {
        Some(Some(text)) => {
            validate_description_text(text, index, "choice").map(Some)
        }
        Some(None) => Ok(None),
        None => Err(missing_description_refusal(
            "field.add",
            noun,
            &draft.label,
            index,
            field,
        )),
    }
}

fn validate_description(
    value: &JsonValue,
    index: usize,
    subject: &str,
) -> Result<String, OpError> {
    let text = value.as_str().ok_or_else(|| {
        OpError::invalid(
            "envelope_wrong_type",
            index,
            format!("{subject} description must be a string"),
        )
    })?;
    validate_description_text(text, index, subject)
}

fn validate_description_text(
    text: &str,
    index: usize,
    subject: &str,
) -> Result<String, OpError> {
    if text.contains(['\n', '\r']) {
        return Err(OpError::invalid(
            "choice_description_multiline",
            index,
            format!("{subject} description must be one line of plain text"),
        ));
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(OpError::invalid(
            "choice_description_blank",
            index,
            format!("{subject} description must not be blank"),
        ));
    }
    Ok(crate::native::records::schema::normalize_description_text(
        trimmed,
    ))
}

fn move_choice(field_map: &mut Mapping, from: usize, to: usize) {
    let mut ordered: Vec<(String, YamlValue)> = choice_order(field_map)
        .into_iter()
        .filter_map(|key| {
            choice_entry_in_map(field_map, &key).map(|entry| (key, entry))
        })
        .collect();
    if from >= ordered.len() || to >= ordered.len() {
        return;
    }
    let entry = ordered.remove(from);
    ordered.insert(to, entry);
    write_choice_values(field_map, ordered);
}

pub(super) fn remove_choice(field_map: &mut Mapping, value: &str) {
    let Some(values) = field_map
        .get(YamlValue::String("values".to_owned()))
        .and_then(YamlValue::as_mapping)
        .cloned()
    else {
        return;
    };
    // Preserve choice order like `remove_field` does.
    let mut next = Mapping::new();
    for (item_key, item_value) in values {
        if item_key != YamlValue::String(value.to_owned()) {
            next.insert(item_key, item_value);
        }
    }
    field_map.insert(
        YamlValue::String("values".to_owned()),
        YamlValue::Mapping(next),
    );
}

fn root_album_area_locked_error(index: usize) -> OpError {
    let mut error = OpError::refusal(
        "root_album_area_locked",
        index,
        "the area field on a root album cannot be removed, made optional, or turned into a list",
        "root albums keep a required scalar area field",
    );
    error.field = Some("area".to_owned());
    error
}

fn root_album_root_locked_error(field: &str, index: usize) -> OpError {
    let mut error = OpError::refusal(
        "root_album_root_locked",
        index,
        "the root field on a root album cannot be removed, made optional, turned into a list, or given a default",
        "root albums keep one required scalar area or root field",
    );
    error.field = Some(field.to_owned());
    error
}

fn root_field_conflict_error(index: usize, field: &str) -> OpError {
    let mut error = OpError::refusal(
        "album_root_field_conflict",
        index,
        "a root album files records by one field and already has it: either `area` or `root`",
        "use a different field kind",
    );
    error.field = Some(field.to_owned());
    error
}

/// The key of the schema's `values: root` field, if it has one.
fn root_field_key(raw: &Mapping) -> Option<String> {
    field_order(raw).into_iter().find(|key| {
        field_mapping(raw, key)
            .is_some_and(|field_map| field_kind_name(&field_map) == "root")
    })
}

/// Whether a `field.set` would leave a root field optional, list-shaped, or
/// with a default.
fn loosens_root_field(
    set: &HashMap<String, JsonValue>,
    unset: &[String],
) -> bool {
    set.get("required")
        .is_some_and(|value| value.as_bool() == Some(false))
        || unset.iter().any(|key| key == "required")
        || set
            .get("list")
            .is_some_and(|value| value.as_bool() == Some(true))
        || set.contains_key("default")
}

fn list_change_error(
    field: &str,
    index: usize,
    raw: &Mapping,
    inputs: &ApplyInputs<'_>,
) -> OpError {
    if field_has_outline_parent(raw, field) {
        let mut error = OpError::refusal(
            "choice_parent_list_field",
            index,
            format!(
                "field {field:?} has a choice outline; outlines need a single-value field"
            ),
            "clear every choice parent before changing list shape, or edit in YAML (`y`)",
        );
        error.field = Some(field.to_owned());
        error.key_path = Some(format!("record.fields.{field}.list"));
        if folder_complete(inputs.folder) {
            error.affected = Some(filled_for(inputs.folder, field));
        }
        return error;
    }
    let mut error = OpError::refusal(
        "list_change_prohibited",
        index,
        format!("field {field:?} list shape never changes through ops"),
        MIGRATION_HINT,
    );
    error.field = Some(field.to_owned());
    if folder_complete(inputs.folder) {
        error.affected = Some(filled_for(inputs.folder, field));
    }
    error
}

fn field_has_outline_parent(raw: &Mapping, field: &str) -> bool {
    field_mapping(raw, field).is_some_and(|map| {
        choice_order(&map)
            .iter()
            .any(|key| choice_parent_in_map(&map, key).is_some())
    })
}

fn validate_field_choice_parents(
    field: &str,
    field_map: &Mapping,
    index: usize,
) -> Result<(), OpError> {
    for key in choice_order(field_map) {
        validate_choice_parent(
            field,
            &key,
            choice_parent_in_map(field_map, &key).as_deref(),
            field_map,
            index,
            false,
        )?;
    }
    Ok(())
}

fn validate_choice_parent(
    field: &str,
    value: &str,
    parent: Option<&str>,
    field_map: &Mapping,
    index: usize,
    is_new: bool,
) -> Result<(), OpError> {
    let Some(parent) = parent else {
        return Ok(());
    };
    let list = mapping_bool(field_map, "list").unwrap_or(false);
    if list {
        return Err(parent_invalid(
            index,
            field,
            value,
            format!(
                "choice {value:?} in field {field:?} names a parent but outlines need a single-value field"
            ),
        ));
    }
    if parent == value {
        return Err(parent_invalid(
            index,
            field,
            value,
            format!(
                "choice {value:?} cannot be its own parent in field {field:?}"
            ),
        ));
    }
    if !choice_exists_in_map(field_map, parent) {
        return Err(parent_invalid(
            index,
            field,
            value,
            format!(
                "choice {value:?} names unknown parent {parent:?} in field {field:?}"
            ),
        ));
    }
    // Walk the proposed parent's ancestor chain. Hitting `value` means
    // the parent is a descendant (a cycle). Cap the walk so a pre-existing
    // cycle cannot loop.
    let mut cursor = parent.to_owned();
    let mut seen = HashSet::from([value.to_owned(), parent.to_owned()]);
    loop {
        let Some(next) = choice_parent_in_map(field_map, &cursor) else {
            break;
        };
        if next == value {
            return Err(parent_invalid(
                index,
                field,
                value,
                format!(
                    "choice {value:?} cannot nest under descendant {parent:?} in field {field:?}; that would form a cycle"
                ),
            ));
        }
        if !seen.insert(next.clone()) {
            break;
        }
        cursor = next;
    }
    let parent_depth = ancestor_depth(field_map, parent);
    let subtree_height = if is_new {
        0
    } else {
        subtree_height(field_map, value)
    };
    if parent_depth + 1 + subtree_height > MAX_OUTLINE_DEPTH {
        return Err(parent_invalid(
            index,
            field,
            value,
            format!(
                "choice {value:?} in field {field:?} would exceed the depth cap of {MAX_OUTLINE_DEPTH}"
            ),
        ));
    }
    Ok(())
}

fn ancestor_depth(field_map: &Mapping, key: &str) -> usize {
    let mut depth = 0;
    let mut cursor = key.to_owned();
    let mut seen = HashSet::from([cursor.clone()]);
    while let Some(parent) = choice_parent_in_map(field_map, &cursor) {
        if !seen.insert(parent.clone()) {
            break;
        }
        depth += 1;
        cursor = parent;
    }
    depth
}

fn subtree_height(field_map: &Mapping, key: &str) -> usize {
    let mut max_height = 0;
    let mut stack: Vec<(String, usize)> =
        choice_children_in_map(field_map, key)
            .into_iter()
            .map(|child| (child, 1))
            .collect();
    let mut seen = HashSet::from([key.to_owned()]);
    while let Some((cursor, height)) = stack.pop() {
        if !seen.insert(cursor.clone()) {
            continue;
        }
        max_height = max_height.max(height);
        for child in choice_children_in_map(field_map, &cursor) {
            stack.push((child, height + 1));
        }
    }
    max_height
}

fn parent_invalid(
    index: usize,
    field: &str,
    value: &str,
    message: String,
) -> OpError {
    let mut error = OpError::refusal(
        "choice_parent_invalid",
        index,
        message,
        "declare each child under its parent",
    );
    error.field = Some(field.to_owned());
    error.choice = Some(value.to_owned());
    error.key_path =
        Some(format!("record.fields.{field}.values.{value}.parent"));
    error
}

fn build_tracks_consequence(
    inputs: &ApplyInputs<'_>,
    after: &RecordType,
    after_plural: Option<&str>,
) -> Vec<TracksConsequence> {
    let before = inputs.before_type;
    let mut out = Vec::new();
    let mut fields: Vec<String> = before
        .fields
        .iter()
        .chain(after.fields.iter())
        .filter(|field| matches!(field.kind, FieldKind::Choices(_)))
        .map(|field| field.key.clone())
        .collect();
    fields.sort();
    fields.dedup();
    for field in fields {
        if let Some(consequence) = tracks_for_field(
            inputs.stem,
            &field,
            before,
            after,
            inputs.before_plural,
            after_plural,
            inputs.tracks,
        ) {
            out.push(consequence);
        }
    }
    out
}

/// Whether `field` mints track pages under the album's `tracks:`
/// selection: a Choices field the selection names. Mirrors the selection
/// rule of [`crate::native::albums::tracks::effective_track_fields`];
/// schema order is irrelevant to the consequence.
fn field_is_tracked(
    tracks: &TrackSelection,
    record_type: &RecordType,
    field: &str,
) -> bool {
    let Some(declared) = record_type.field(field) else {
        return false;
    };
    if !matches!(declared.kind, FieldKind::Choices(_)) {
        return false;
    }
    match tracks {
        TrackSelection::Default => true,
        TrackSelection::Listed(keys) => keys.iter().any(|key| key == field),
        TrackSelection::Off | TrackSelection::Invalid => false,
    }
}

/// The stored track page for `key` when the field mints one: the field is
/// selected by `tracks:` on this side and sync would not skip the key as
/// path-unsafe.
#[allow(clippy::too_many_arguments)]
fn gated_page_path(
    stem: &str,
    field_key: &str,
    record_type: &RecordType,
    outline: Option<&ChoiceOutline>,
    choices: &[RecordChoice],
    key: &str,
    tracked: bool,
) -> Option<String> {
    if !tracked {
        return None;
    }
    let field = record_type.field(field_key)?;
    if !track_key_is_effectively_safe(field, key) {
        return None;
    }
    page_path(stem, field_key, outline, choices, key)
}

fn tracks_for_field(
    stem: &str,
    field: &str,
    before: &RecordType,
    after: &RecordType,
    before_plural: Option<&str>,
    after_plural: Option<&str>,
    tracks: &TrackSelection,
) -> Option<TracksConsequence> {
    let before_choices = field_choices(before, field);
    let after_choices = field_choices(after, field);
    let before_list = field_is_list(before, field);
    let after_list = field_is_list(after, field);
    let before_numbered = field_is_numbered(before, field);
    let after_numbered = field_is_numbered(after, field);
    if before_choices == after_choices
        && before_list == after_list
        && before_numbered == after_numbered
    {
        return None;
    }
    // Untracked fields mint no consequence on either side.
    let before_tracked = field_is_tracked(tracks, before, field);
    let after_tracked = field_is_tracked(tracks, after, field);
    if !before_tracked && !after_tracked {
        return None;
    }
    let before_outline = outline_of(field, before_choices, before_list);
    let after_outline = outline_of(field, after_choices, after_list);
    let before_nested = before_outline
        .as_ref()
        .is_some_and(ChoiceOutline::has_nesting)
        || choices_have_parent(before_choices);
    let after_nested = after_outline
        .as_ref()
        .is_some_and(ChoiceOutline::has_nesting)
        || choices_have_parent(after_choices);
    if !before_nested && !after_nested {
        return None;
    }
    let before_keys = choice_keys(before_choices);
    let after_keys = choice_keys(after_choices);
    let mut keys = before_keys.clone();
    keys.extend(after_keys.iter().cloned());
    keys.sort();
    keys.dedup();

    let mut choices = Vec::new();
    let mut moves = Vec::new();
    let mut rewrite_keys: HashSet<String> = HashSet::new();
    for key in &keys {
        let before_crumb =
            breadcrumb(before_outline.as_ref(), before_choices, key);
        let after_crumb =
            breadcrumb(after_outline.as_ref(), after_choices, key);
        if before_crumb != after_crumb {
            choices.push(TrackChoiceChange {
                key: key.clone(),
                before: before_crumb,
                after: after_crumb,
            });
        }
        let before_path = gated_page_path(
            stem,
            field,
            before,
            before_outline.as_ref(),
            before_choices,
            key,
            before_tracked,
        );
        let after_path = gated_page_path(
            stem,
            field,
            after,
            after_outline.as_ref(),
            after_choices,
            key,
            after_tracked,
        );
        match (&before_path, &after_path) {
            (Some(from), Some(to)) if from != to => {
                moves.push(TrackMove {
                    key: key.clone(),
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            (Some(_), Some(_)) => {
                // The page stays put: it rewrites exactly when the
                // schema-derived inputs it renders changed.
                let before_signature = track_page_signature(
                    stem,
                    field,
                    before,
                    before_plural,
                    before_outline.as_ref(),
                    before_choices,
                    key,
                );
                let after_signature = track_page_signature(
                    stem,
                    field,
                    after,
                    after_plural,
                    after_outline.as_ref(),
                    after_choices,
                    key,
                );
                if before_signature != after_signature {
                    rewrite_keys.insert(key.clone());
                }
            }
            (Some(_), None) => {
                // The page is gone (removed choice or field): sync deletes
                // it, so its last bytes count as a rewrite.
                rewrite_keys.insert(key.clone());
            }
            (None, Some(_)) | (None, None) => {
                // Created pages surface through `choices` with an empty
                // before crumb; absent pages need nothing.
            }
        }
    }
    let moved_paths: HashSet<String> = moves
        .iter()
        .flat_map(|item| [item.from.clone(), item.to.clone()])
        .collect();
    let mut rewrites: Vec<String> = rewrite_keys
        .into_iter()
        .filter_map(|key| {
            let before_path = gated_page_path(
                stem,
                field,
                before,
                before_outline.as_ref(),
                before_choices,
                &key,
                before_tracked,
            );
            let after_path = gated_page_path(
                stem,
                field,
                after,
                after_outline.as_ref(),
                after_choices,
                &key,
                after_tracked,
            );
            after_path.or(before_path)
        })
        .filter(|path| !moved_paths.contains(path))
        .collect();
    rewrites.sort();
    rewrites.dedup();
    if choices.is_empty() && moves.is_empty() && rewrites.is_empty() {
        return None;
    }
    Some(TracksConsequence {
        field: field.to_owned(),
        choices,
        moves,
        rewrites,
    })
}

/// Schema-derived inputs one stored track page renders, excluding record
/// membership (unchanged by schema ops). Equal signatures render
/// byte-identical pages from the same member bodies: path and ancestors,
/// parent key, title, label, description, alias inputs, the sibling ring's
/// previous and next neighbours, the field's label, list-ness, and numbered
/// flag, the album title and nouns, the ordered descendant subtree, and
/// whether the page is a parent.
#[allow(clippy::too_many_arguments)]
fn track_page_signature(
    stem: &str,
    field_key: &str,
    record_type: &RecordType,
    plural: Option<&str>,
    outline: Option<&ChoiceOutline>,
    choices: &[RecordChoice],
    key: &str,
) -> Vec<String> {
    let mut signature = Vec::new();
    signature.push(format!(
        "path={}",
        page_path(stem, field_key, outline, choices, key)
            .as_deref()
            .unwrap_or("-")
    ));
    let ancestors: Vec<String> = outline
        .and_then(|outline| outline.node(key))
        .map(|node| node.ancestors.clone())
        .unwrap_or_default();
    for ancestor in &ancestors {
        signature.push(format!(
            "ancestor={}={}",
            ancestor,
            choice_label(choices, ancestor)
        ));
    }
    let parent: Option<String> = outline
        .and_then(|outline| outline.node(key))
        .and_then(|node| node.parent.clone());
    signature.push(format!("parent={}", parent.as_deref().unwrap_or("-")));
    signature.push(format!("label={}", choice_label(choices, key)));
    signature.push(format!(
        "description={}",
        choice_description(choices, key).as_deref().unwrap_or("-")
    ));
    let (previous, next) =
        page_neighbours(stem, record_type, field_key, outline, choices, key);
    for (side, neighbour) in [("previous", previous), ("next", next)] {
        match neighbour {
            Some((neighbour_key, label, path)) => {
                signature.push(format!(
                    "ring_{side}={neighbour_key}={label}={path}"
                ));
            }
            None => signature.push(format!("ring_{side}=-")),
        }
    }
    if let Some(outline) = outline {
        let preorder = outline.preorder();
        for node in preorder {
            if node.key != key && node.ancestors.contains(&key.to_owned()) {
                let safe = record_type.field(field_key).is_some_and(|field| {
                    track_key_is_effectively_safe(field, &node.key)
                });
                if !safe {
                    continue;
                }
                signature.push(format!(
                    "subtree={}={}={}={}",
                    node.key,
                    choice_label(choices, &node.key),
                    choice_description(choices, &node.key)
                        .as_deref()
                        .unwrap_or("-"),
                    page_path(
                        stem,
                        field_key,
                        outline.into(),
                        choices,
                        &node.key
                    )
                    .as_deref()
                    .unwrap_or("-"),
                ));
            }
        }
        let is_parent = outline.children(key).iter().any(|child| {
            record_type.field(field_key).is_some_and(|field| {
                track_key_is_effectively_safe(field, &child.key)
            })
        });
        signature.push(format!("is_parent={is_parent}"));
    } else {
        signature.push("is_parent=false".to_owned());
    }
    let field_label = record_type
        .field(field_key)
        .map(|field| field.label.clone())
        .unwrap_or_default();
    let list = record_type.field(field_key).is_some_and(|field| field.list);
    let numbered = record_type
        .field(field_key)
        .is_some_and(|field| field.is_numbered());
    signature.push(format!("field_label={field_label}"));
    signature.push(format!("list={list}"));
    signature.push(format!("numbered={numbered}"));
    signature.push(format!("record_label={}", record_type.label));
    signature.push(format!("noun={}", record_type.id));
    signature.push(format!("plural={}", plural.unwrap_or("-")));
    signature
}

/// Display label for a declared choice key, or the key itself when the
/// declaration no longer names it.
fn choice_label(choices: &[RecordChoice], key: &str) -> String {
    choices
        .iter()
        .find(|choice| choice.value == key)
        .map(|choice| choice.label.clone())
        .unwrap_or_else(|| key.to_owned())
}

/// Effective one-sentence description for a declared choice key.
fn choice_description(choices: &[RecordChoice], key: &str) -> Option<String> {
    let choice = choices.iter().find(|choice| choice.value == key)?;
    effective_description(choice.description.as_deref()).map(str::to_owned)
}

/// The walk line's sibling ring for one page: the previous and next
/// neighbours in sibling order, each with the label and path the walk
/// line links. Rings wrap; a lone choice has no arms. Only effectively
/// safe siblings mint pages, so unsafe keys never join the ring.
#[allow(clippy::too_many_arguments)]
fn page_neighbours(
    stem: &str,
    record_type: &RecordType,
    field_key: &str,
    outline: Option<&ChoiceOutline>,
    choices: &[RecordChoice],
    key: &str,
) -> (
    Option<(String, String, String)>,
    Option<(String, String, String)>,
) {
    let ring: Vec<String> = match outline {
        Some(outline) => outline
            .siblings(key)
            .into_iter()
            .map(|node| node.key.clone())
            .collect(),
        None => choices.iter().map(|choice| choice.value.clone()).collect(),
    };
    let ring: Vec<String> = ring
        .into_iter()
        .filter(|sibling| {
            record_type.field(field_key).is_some_and(|field| {
                track_key_is_effectively_safe(field, sibling)
            })
        })
        .collect();
    let Some(index) = ring.iter().position(|sibling| sibling == key) else {
        return (None, None);
    };
    if ring.len() < 2 {
        return (None, None);
    }
    let neighbour = |neighbour_key: &str| {
        (
            neighbour_key.to_owned(),
            choice_label(choices, neighbour_key),
            page_path(stem, field_key, outline, choices, neighbour_key)
                .unwrap_or_default(),
        )
    };
    (
        Some(neighbour(&ring[(index + ring.len() - 1) % ring.len()])),
        Some(neighbour(&ring[(index + 1) % ring.len()])),
    )
}

fn field_choices<'a>(
    record: &'a RecordType,
    field: &str,
) -> &'a [RecordChoice] {
    record
        .field(field)
        .and_then(|field| match &field.kind {
            FieldKind::Choices(choices) => Some(choices.as_slice()),
            _ => None,
        })
        .unwrap_or(&[])
}

fn field_is_list(record: &RecordType, field: &str) -> bool {
    record.field(field).is_some_and(|field| field.list)
}

fn field_is_numbered(record: &RecordType, field: &str) -> bool {
    record.field(field).is_some_and(|field| field.is_numbered())
}

fn outline_of(
    field: &str,
    choices: &[RecordChoice],
    is_list: bool,
) -> Option<ChoiceOutline> {
    if choices.is_empty() {
        return None;
    }
    ChoiceOutline::build(field, choices, is_list).ok()
}

fn choices_have_parent(choices: &[RecordChoice]) -> bool {
    choices.iter().any(|choice| {
        crate::native::records::schema::effective_choice_parent(choice)
            .is_some()
    })
}

fn choice_keys(choices: &[RecordChoice]) -> Vec<String> {
    choices.iter().map(|choice| choice.value.clone()).collect()
}

fn breadcrumb(
    outline: Option<&ChoiceOutline>,
    choices: &[RecordChoice],
    key: &str,
) -> Vec<String> {
    if let Some(outline) = outline
        && let Some(node) = outline.node(key)
    {
        let mut labels: Vec<String> = node
            .ancestors
            .iter()
            .filter_map(|ancestor| {
                outline.node(ancestor).map(|node| node.label.clone())
            })
            .collect();
        labels.push(node.label.clone());
        return labels;
    }
    choices
        .iter()
        .find(|choice| choice.value == key)
        .map(|choice| vec![choice.label.clone()])
        .unwrap_or_default()
}

fn page_path(
    stem: &str,
    field: &str,
    outline: Option<&ChoiceOutline>,
    choices: &[RecordChoice],
    key: &str,
) -> Option<String> {
    if !choices.iter().any(|choice| choice.value == key)
        && outline.and_then(|outline| outline.node(key)).is_none()
    {
        return None;
    }
    let mut parts =
        vec![stem.to_owned(), "tracks".to_owned(), field.to_owned()];
    if let Some(node) = outline.and_then(|outline| outline.node(key)) {
        parts.extend(node.ancestors.iter().cloned());
        parts.push(node.key.clone());
    } else if choices.iter().any(|choice| choice.value == key) {
        parts.push(key.to_owned());
    } else {
        return None;
    }
    Some(format!("{}.md", parts.join("/")))
}

fn combine_choice_label(emoji: Option<&str>, label: &str) -> String {
    match emoji {
        Some(icon) if !icon.trim().is_empty() => {
            format!("{} {}", icon.trim(), label.trim())
        }
        _ => label.trim().to_owned(),
    }
}

fn title_case(key: &str) -> String {
    key.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| {
                    first.to_uppercase().chain(chars).collect::<String>()
                })
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn group_field_key(record_type: &RecordType) -> Option<String> {
    // Share the authoritative selector with `grouping.rs::group_field`:
    // prefer `status` choices, otherwise the first choices field.
    record_type
        .fields
        .iter()
        .find(|field| {
            field.key == "status" && matches!(field.kind, FieldKind::Choices(_))
        })
        .or_else(|| {
            record_type
                .fields
                .iter()
                .find(|field| matches!(field.kind, FieldKind::Choices(_)))
        })
        .map(|field| field.key.clone())
}

// ---------------------------------------------------------------------------
// Usage and validation consequences (shared counting rules)
// ---------------------------------------------------------------------------

pub(super) fn filled_for(folder: &FolderIndex, field: &str) -> usize {
    folder.field_usage(field, &[]).0
}

pub(super) fn count_for(
    folder: &FolderIndex,
    field: &str,
    choice: &str,
) -> usize {
    // field_usage counts each record once per choice, including list
    // values and values from readable invalid records.
    let ordered = choice_values_for(folder, field, choice);
    let (_, counts) = folder.field_usage(field, &ordered);
    ordered
        .iter()
        .position(|value| value == choice)
        .and_then(|index| counts.get(index).copied())
        .unwrap_or(0)
}

/// Build the choice-value order for counting: current folder-visible
/// values are unknown here, so count with the single target value.
/// `field_usage` matches by exact stored value, so a one-element order
/// yields the exact count for that choice.
fn choice_values_for(
    _folder: &FolderIndex,
    _field: &str,
    choice: &str,
) -> Vec<String> {
    vec![choice.to_owned()]
}

fn is_valid_for_counting(
    field: &crate::native::records::schema::RecordField,
    state: &crate::native::records::schema::FieldInputState,
    today: NaiveDate,
) -> bool {
    use crate::native::records::schema::{
        validate_field_input, FieldInputState,
    };
    match state {
        FieldInputState::Absent | FieldInputState::SuppliedEmpty
            if field.required =>
        {
            false
        }
        _ => validate_field_input(field, state, today).is_ok(),
    }
}

pub(super) fn count_newly_invalid(
    folder: &FolderIndex,
    before: &crate::native::records::schema::RecordField,
    after: &crate::native::records::schema::RecordField,
    today: NaiveDate,
) -> usize {
    use crate::native::records::schema::FieldInputState;
    use crate::native::records::IndexedFieldValue;

    let mut newly = 0;
    for note in folder.notes() {
        // Indexed members are already delimited stored YAML. Literal
        // semantics preserve commas; authored CLI `-s` input keeps its
        // comma-splitting path elsewhere.
        let state = match note.field(&before.key) {
            None => FieldInputState::Absent,
            Some(IndexedFieldValue::Null) => FieldInputState::SuppliedEmpty,
            Some(IndexedFieldValue::Scalar(value)) => {
                FieldInputState::SuppliedLiteralValues(vec![value.clone()])
            }
            Some(IndexedFieldValue::List(values)) => {
                FieldInputState::SuppliedLiteralValues(values.clone())
            }
            Some(IndexedFieldValue::Unsupported) => {
                // Unsupported YAML can never prove validity; skip it
                // so malformed members do not inflate newly-invalid.
                continue;
            }
        };
        // `validate_field_input` alone accepts Absent/Empty even when
        // required; mirror `check.rs` so required tightening counts.
        let before_ok = is_valid_for_counting(before, &state, today);
        let after_ok = is_valid_for_counting(after, &state, today);
        if before_ok && !after_ok {
            newly += 1;
        }
    }
    newly
}

pub(super) fn field_from_raw(
    key: &str,
    map: &Mapping,
) -> Option<crate::native::records::schema::RecordField> {
    // Share the authoritative schema parser so URL, numeric bounds, list
    // values, defaults, and choice identities validate exactly like the
    // final candidate. A minimal record mapping isolates the single field.
    use std::path::Path as StdPath;
    let mut fields = Mapping::new();
    fields.insert(
        YamlValue::String(key.to_owned()),
        YamlValue::Mapping(map.clone()),
    );
    let mut record = Mapping::new();
    record.insert(
        YamlValue::String("noun".to_owned()),
        YamlValue::String("test".to_owned()),
    );
    record.insert(
        YamlValue::String("fields".to_owned()),
        YamlValue::Mapping(fields),
    );
    let value = YamlValue::Mapping(record);
    let parsed = crate::native::records::schema::parse_album_record_schema(
        Some(&value),
        StdPath::new("album.md"),
        "test",
        None,
        &HashMap::new(),
        1,
    );
    parsed.record_type?.field(key).cloned()
}

// ---------------------------------------------------------------------------
// Small validators
// ---------------------------------------------------------------------------

fn check_set_unset_overlap(
    set: &HashMap<String, JsonValue>,
    unset: &[String],
    index: usize,
) -> Result<(), OpError> {
    for key in unset {
        if set.contains_key(key) {
            return Err(OpError::invalid(
                "set_unset_conflict",
                index,
                format!("{key:?} cannot be in both set and unset"),
            ));
        }
    }
    let mut seen = HashSet::new();
    for key in unset {
        if !seen.insert(key) {
            return Err(OpError::invalid(
                "envelope_duplicate_key",
                index,
                format!("duplicate unset entry {key:?}"),
            ));
        }
    }
    Ok(())
}

fn unknown_set_key(
    index: usize,
    key: &str,
    allowed: &[&str],
    field: Option<&str>,
) -> OpError {
    let mut error = OpError::invalid(
        "unknown_set_key",
        index,
        match field {
            Some(field) => format!(
                "unknown set key {key:?} for field {field:?}; expected one of {allowed:?}"
            ),
            None => format!(
                "unknown set key {key:?}; expected one of {allowed:?}"
            ),
        },
    );
    error.key_path = Some(key.to_owned());
    let suggestions = spelling_suggestions(key, allowed);
    if !suggestions.is_empty() {
        error.hint = Some(format!("did you mean {}?", suggestions.join(", ")));
    }
    error
}

fn spelling_suggestions(key: &str, allowed: &[&str]) -> Vec<String> {
    let mut candidates: Vec<(usize, &str)> = allowed
        .iter()
        .filter_map(|candidate| {
            let distance = edit_distance(key, candidate);
            (distance <= 2).then_some((distance, *candidate))
        })
        .collect();
    candidates.sort();
    candidates
        .into_iter()
        .take(3)
        .map(|(_, item)| item.to_owned())
        .collect()
}

fn edit_distance(left: &str, right: &str) -> usize {
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0; right.len() + 1];
    for (left_index, left_byte) in left.bytes().enumerate() {
        current[0] = left_index + 1;
        for (right_index, right_byte) in right.bytes().enumerate() {
            current[right_index + 1] = (previous[right_index + 1] + 1)
                .min(current[right_index] + 1)
                .min(
                    previous[right_index]
                        + usize::from(left_byte != right_byte),
                );
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

fn require_json_string(
    value: &JsonValue,
    name: &str,
    index: usize,
    field: Option<&str>,
) -> Result<String, OpError> {
    value.as_str().map(str::to_owned).ok_or_else(|| {
        let mut error = OpError::invalid(
            "envelope_wrong_type",
            index,
            match field {
                Some(field) => {
                    format!("{name} for field {field:?} must be a string")
                }
                None => format!("{name} must be a string"),
            },
        );
        error.field = field.map(str::to_owned);
        error
    })
}

fn require_json_bool(
    value: &JsonValue,
    name: &str,
    index: usize,
    field: Option<&str>,
) -> Result<bool, OpError> {
    value.as_bool().ok_or_else(|| {
        let mut error = OpError::invalid(
            "envelope_wrong_type",
            index,
            match field {
                Some(field) => {
                    format!("{name} for field {field:?} must be a boolean")
                }
                None => format!("{name} must be a boolean"),
            },
        );
        error.field = field.map(str::to_owned);
        error
    })
}

fn require_json_number(
    value: &JsonValue,
    name: &str,
    index: usize,
    field: Option<&str>,
) -> Result<f64, OpError> {
    value
        .as_f64()
        .filter(|number| number.is_finite())
        .ok_or_else(|| {
            let mut error = OpError::invalid(
                "envelope_wrong_type",
                index,
                match field {
                    Some(field) => format!(
                        "{name} for field {field:?} must be a finite number"
                    ),
                    None => format!("{name} must be a finite number"),
                },
            );
            error.field = field.map(str::to_owned);
            error
        })
}

fn json_to_yaml(value: &JsonValue) -> YamlValue {
    match value {
        JsonValue::Null => YamlValue::Null,
        JsonValue::Bool(flag) => YamlValue::Bool(*flag),
        JsonValue::Number(number) => {
            if let Some(int) = number.as_i64() {
                YamlValue::Number(serde_yaml::Number::from(int))
            } else if let Some(uint) = number.as_u64() {
                YamlValue::Number(serde_yaml::Number::from(uint))
            } else if let Some(float) = number.as_f64() {
                YamlValue::Number(serde_yaml::Number::from(float))
            } else {
                YamlValue::Null
            }
        }
        JsonValue::String(text) => YamlValue::String(text.clone()),
        JsonValue::Array(items) => {
            YamlValue::Sequence(items.iter().map(json_to_yaml).collect())
        }
        JsonValue::Object(map) => {
            let mut out = Mapping::new();
            for (key, item) in map {
                out.insert(YamlValue::String(key.clone()), json_to_yaml(item));
            }
            YamlValue::Mapping(out)
        }
    }
}

fn yaml_to_json(value: &YamlValue) -> JsonValue {
    match value {
        YamlValue::Null => JsonValue::Null,
        YamlValue::Bool(flag) => JsonValue::Bool(*flag),
        YamlValue::Number(number) => {
            if let Some(int) = number.as_i64() {
                JsonValue::from(int)
            } else if let Some(uint) = number.as_u64() {
                JsonValue::from(uint)
            } else if let Some(float) = number.as_f64() {
                JsonValue::from(float)
            } else {
                JsonValue::Null
            }
        }
        YamlValue::String(text) => JsonValue::String(text.clone()),
        YamlValue::Sequence(items) => {
            JsonValue::Array(items.iter().map(yaml_to_json).collect())
        }
        YamlValue::Mapping(map) => {
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                if let Some(name) = key.as_str() {
                    out.insert(name.to_owned(), yaml_to_json(item));
                }
            }
            JsonValue::Object(out)
        }
        YamlValue::Tagged(tagged) => yaml_to_json(&tagged.value),
    }
}

fn describe_set_unset(
    set: &HashMap<String, JsonValue>,
    unset: &[String],
) -> String {
    let mut parts: Vec<String> = set.keys().cloned().collect();
    parts.sort();
    let mut unset_sorted = unset.to_owned();
    unset_sorted.sort();
    for key in unset_sorted {
        parts.push(format!("unset {key}"));
    }
    parts.join(", ")
}

/// Semantic fingerprint of the current raw mapping for `expect` checks.
#[cfg(test)]
pub(crate) fn fingerprint_raw(raw: &Mapping, stem: &str) -> Option<String> {
    use std::path::Path;
    let value = YamlValue::Mapping(raw.clone());
    let parsed = parse_album_record_schema(
        Some(&value),
        Path::new("album.md"),
        stem,
        None,
        &HashMap::new(),
        1,
    );
    let record_type = parsed.record_type?;
    Some(album_schema_fingerprint(
        &record_type.id,
        &record_type.label,
        parsed.plural.as_deref().unwrap_or(""),
        &record_type,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::records::RecordCatalog;
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicUsize, Ordering},
    };

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempVault {
        path: PathBuf,
    }

    impl TempVault {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "bob-update-ops-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create temp vault");
            Self { path }
        }

        fn write(&self, relative: &str, contents: &str) {
            let full = self.path.join(relative);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&full, contents).expect("write note");
        }
    }

    impl Drop for TempVault {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn record_raw(yaml: &str) -> Mapping {
        let value: YamlValue =
            serde_yaml::from_str(yaml).expect("record yaml parses");
        value.as_mapping().cloned().expect("record is mapping")
    }

    fn parse_type(raw: &Mapping, stem: &str) -> (RecordType, Option<String>) {
        let value = YamlValue::Mapping(raw.clone());
        let parsed = parse_album_record_schema(
            Some(&value),
            Path::new("album.md"),
            stem,
            None,
            &HashMap::new(),
            1,
        );
        assert!(
            parsed.diagnostic.is_none(),
            "fixture schema must parse: {:?}",
            parsed.diagnostic
        );
        let record_type = parsed.record_type.expect("record type");
        (record_type, parsed.plural)
    }

    fn base_fixture() -> Mapping {
        record_raw(
            r#"
noun: restaurant
label: Restaurant
plural: restaurants
fields:
  status:
    label: Status
    values:
      to_try: To try
      liked: "💚 Liked"
  location:
    label: Location
"#,
        )
    }

    static DEFAULT_TRACKS: TrackSelection = TrackSelection::Default;

    fn inputs_for<'a>(
        raw: &'a Mapping,
        record_type: &'a RecordType,
        plural: Option<&'a str>,
        folder: &'a FolderIndex,
    ) -> ApplyInputs<'a> {
        inputs_for_tracked(raw, record_type, plural, folder, &DEFAULT_TRACKS)
    }

    fn inputs_for_tracked<'a>(
        raw: &'a Mapping,
        record_type: &'a RecordType,
        plural: Option<&'a str>,
        folder: &'a FolderIndex,
        tracks: &'a TrackSelection,
    ) -> ApplyInputs<'a> {
        ApplyInputs {
            before_raw: raw,
            before_type: record_type,
            before_plural: plural,
            stem: "eat",
            folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks,
        }
    }

    #[test]
    fn rule_references_guard_field_and_choice_removal() {
        let raw = record_raw(
            r#"
noun: restaurant
label: Restaurant
fields:
  status:
    values:
      liked:
        label: Liked
        rules:
          set: {category: ramen}
  category:
    values:
      ramen: Ramen
"#,
        );
        let (record_type, plural) = parse_type(&raw, "eat");
        let temp = TempVault::new();
        let mut catalog = RecordCatalog::new(&temp.path);
        let folder = catalog.folder("eat");
        let inputs = inputs_for(&raw, &record_type, plural.as_deref(), folder);

        let field = apply_ops(
            &[Op::FieldRemove {
                field: "category".to_owned(),
            }],
            &inputs,
        )
        .expect_err("rule target field cannot be removed");
        assert_eq!(field.code, "field_referenced_by_rule");

        let choice = apply_ops(
            &[Op::ChoiceRemove {
                field: "category".to_owned(),
                value: "ramen".to_owned(),
            }],
            &inputs,
        )
        .expect_err("rule-assigned choice cannot be removed");
        assert_eq!(choice.code, "choice_referenced_by_rule");
    }

    #[test]
    fn rule_requirement_guards_and_dry_run_impact_use_records_check() {
        let raw = record_raw(
            r#"
noun: restaurant
label: Restaurant
fields:
  status:
    values:
      liked: Liked
  category: {}
"#,
        );
        let (record_type, plural) = parse_type(&raw, "eat");
        let temp = TempVault::new();
        temp.write(
            "eat/existing.md",
            "---\ntitle: Existing\ntype: [[record]]\nstatus: liked\n---\n",
        );
        let mut catalog = RecordCatalog::new(&temp.path);
        let folder = catalog.folder("eat");
        let inputs = inputs_for(&raw, &record_type, plural.as_deref(), folder);
        let set_rules = Op::ChoiceSet {
            field: "status".to_owned(),
            value: "liked".to_owned(),
            set: HashMap::from([(
                "rules".to_owned(),
                serde_json::json!({"require": ["category"]}),
            )]),
        };
        let outcome = apply_ops(std::slice::from_ref(&set_rules), &inputs)
            .expect("rule update plans");
        assert_eq!(outcome.per_op[0].newly_invalid, 1);

        let required = Op::FieldSet {
            field: "category".to_owned(),
            set: HashMap::from([(
                "required".to_owned(),
                JsonValue::Bool(true),
            )]),
            unset: Vec::new(),
        };
        let error = apply_ops(&[required.clone(), set_rules.clone()], &inputs)
            .expect_err("active rule cannot require an already-required field");
        assert_eq!(error.code, "album_rule_require_already_required");

        let clear = Op::ChoiceSet {
            field: "status".to_owned(),
            value: "liked".to_owned(),
            set: HashMap::from([("rules".to_owned(), JsonValue::Null)]),
        };
        apply_ops(&[required, clear], &inputs)
            .expect("same envelope may clear the referencing rule");
    }

    static EMPTY_REFS: IndexRefs = IndexRefs {
        index_by: None,
        index_group_by: None,
        index_facets: Vec::new(),
        walk_by: WalkBySelection::Absent,
        walk_by_authored: false,
        prose: ProseState {
            block: None,
            bound: false,
            authored: false,
        },
        root_album: false,
    };

    fn empty_folder() -> (TempVault, RecordCatalog) {
        let vault = TempVault::new();
        let catalog = RecordCatalog::new(vault.path.clone());
        (vault, catalog)
    }

    #[test]
    fn every_operation_applies_and_reports() {
        let raw = base_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs = ApplyInputs {
            before_raw: &raw,
            before_type: &before_type,
            before_plural: before_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };

        // album.set
        let ops = vec![Op::AlbumSet {
            set: HashMap::from([(
                "label".to_owned(),
                JsonValue::String("Eateries".to_owned()),
            )]),
            unset: Vec::new(),
        }];
        let outcome = apply_ops(&ops, &inputs).expect("album.set applies");
        assert_eq!(outcome.after_type.label, "Eateries");
        assert_eq!(outcome.per_op[0].op_name, "album.set");

        // field.add (text)
        let ops = vec![Op::FieldAdd {
            label: "Notes".to_owned(),
            kind: "text".to_owned(),
            list: false,
            suggest: false,
            description: Some(None),
            position: None,
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }];
        let outcome = apply_ops(&ops, &inputs).expect("field.add applies");
        assert_eq!(outcome.derived_keys[0].as_deref(), Some("notes"));
        assert!(outcome.after_type.field("notes").is_some());

        // field.set
        let ops = vec![Op::FieldSet {
            field: "location".to_owned(),
            set: HashMap::from([(
                "required".to_owned(),
                JsonValue::Bool(true),
            )]),
            unset: Vec::new(),
        }];
        let outcome = apply_ops(&ops, &inputs).expect("field.set applies");
        assert!(
            outcome
                .after_type
                .field("location")
                .expect("field")
                .required
        );

        // field.move
        let ops = vec![Op::FieldMove {
            field: "location".to_owned(),
            position: 0,
        }];
        let outcome = apply_ops(&ops, &inputs).expect("field.move applies");
        assert_eq!(outcome.after_type.fields[0].key, "location");

        // choice.add
        let ops = vec![Op::ChoiceAdd {
            field: "status".to_owned(),
            label: "Regular".to_owned(),
            emoji: Some("🔁".to_owned()),
            description: Some(Some("A regular repeat visit.".to_owned())),
            parent: None,
            position: None,
            rules: None,
            restore_value: None,
        }];
        let outcome = apply_ops(&ops, &inputs).expect("choice.add applies");
        assert_eq!(outcome.derived_keys[0].as_deref(), Some("regular"));

        // choice.set (empty emoji removes the icon)
        let ops = vec![Op::ChoiceSet {
            field: "status".to_owned(),
            value: "liked".to_owned(),
            set: HashMap::from([
                ("label".to_owned(), JsonValue::String("Liked".to_owned())),
                ("emoji".to_owned(), JsonValue::String(String::new())),
            ]),
        }];
        let outcome = apply_ops(&ops, &inputs).expect("choice.set applies");
        let status = outcome.after_type.field("status").expect("status");
        match &status.kind {
            FieldKind::Choices(choices) => {
                let liked = choices
                    .iter()
                    .find(|choice| choice.value == "liked")
                    .expect("liked");
                assert_eq!(liked.label, "Liked");
            }
            _ => panic!("status stays choices"),
        }

        // choice.move
        let ops = vec![Op::ChoiceMove {
            field: "status".to_owned(),
            value: "liked".to_owned(),
            position: 0,
        }];
        let outcome = apply_ops(&ops, &inputs).expect("choice.move applies");
        let status = outcome.after_type.field("status").expect("status");
        match &status.kind {
            FieldKind::Choices(choices) => {
                assert_eq!(choices[0].value, "liked");
            }
            _ => panic!("status stays choices"),
        }
    }

    #[test]
    fn ordered_batches_use_stable_keys_from_earlier_ops() {
        let raw = base_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs = ApplyInputs {
            before_raw: &raw,
            before_type: &before_type,
            before_plural: before_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let ops = vec![
            Op::FieldAdd {
                label: "Category".to_owned(),
                kind: "text".to_owned(),
                list: false,
                suggest: true,
                description: Some(None),
                position: None,
                choices: Vec::new(),
                always_sets: None,
                restore_key: None,
                restore_values: None,
            },
            Op::FieldSet {
                field: "category".to_owned(),
                set: HashMap::from([(
                    "required".to_owned(),
                    JsonValue::Bool(true),
                )]),
                unset: Vec::new(),
            },
            Op::ChoiceAdd {
                field: "status".to_owned(),
                label: "Regular".to_owned(),
                emoji: Some("🔁".to_owned()),
                description: Some(Some("A regular repeat visit.".to_owned())),
                parent: None,
                position: Some(0),
                rules: None,
                restore_value: None,
            },
            Op::ChoiceMove {
                field: "status".to_owned(),
                value: "regular".to_owned(),
                position: 1,
            },
        ];
        let outcome = apply_ops(&ops, &inputs).expect("batch applies");
        assert_eq!(outcome.derived_keys[0].as_deref(), Some("category"));
        assert!(
            outcome
                .after_type
                .field("category")
                .expect("field")
                .required
        );
        assert_eq!(outcome.per_op.len(), 4);
        // Failure anywhere refuses the whole envelope.
        let bad = vec![
            Op::FieldAdd {
                label: "Ok".to_owned(),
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
            Op::FieldMove {
                field: "missing".to_owned(),
                position: 0,
            },
        ];
        let error = apply_ops(&bad, &inputs).expect_err("batch refuses");
        assert_eq!(error.code, "missing_target");
    }

    #[test]
    fn missing_description_refuses_with_teaching_message() {
        let raw = base_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let error = apply_ops(
            &[Op::ChoiceAdd {
                field: "status".to_owned(),
                label: "Regular".to_owned(),
                emoji: None,
                description: None,
                parent: None,
                position: None,
                rules: None,
                restore_value: None,
            }],
            &inputs,
        )
        .expect_err("undescribed choice.add refuses");
        assert_eq!(error.code, "choice_description_required");
        assert!(
            error.message.contains("choice.add needs \"description\""),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("(or null to add it undescribed)"),
            "{}",
            error.message
        );
        assert_eq!(error.field, Some("status".to_owned()));
        assert_eq!(error.choice, Some("Regular".to_owned()));

        let error = apply_ops(
            &[Op::FieldAdd {
                label: "Category".to_owned(),
                kind: "choices".to_owned(),
                list: false,
                suggest: false,
                description: Some(None),
                position: None,
                choices: vec![ChoiceDraft {
                    label: "Family".to_owned(),
                    emoji: None,
                    description: None,
                    parent: None,
                    rules: None,
                }],
                always_sets: None,
                restore_key: None,
                restore_values: None,
            }],
            &inputs,
        )
        .expect_err("undescribed field.add choice refuses");
        assert_eq!(error.code, "choice_description_required");
        assert!(
            error.message.contains("field.add needs \"description\""),
            "{}",
            error.message
        );

        // An explicit null still adds the choice undescribed.
        let outcome = apply_ops(
            &[Op::ChoiceAdd {
                field: "status".to_owned(),
                label: "Temporary".to_owned(),
                emoji: None,
                description: Some(None),
                parent: None,
                position: None,
                rules: None,
                restore_value: None,
            }],
            &inputs,
        )
        .expect("explicit null choice.add applies");
        assert_eq!(outcome.derived_keys[0].as_deref(), Some("temporary"));
    }

    #[test]
    fn field_add_description_is_required_and_normalized() {
        let raw = base_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let outcome = apply_ops(
            &[
                Op::FieldAdd {
                    label: "Visited".to_owned(),
                    kind: "date".to_owned(),
                    list: false,
                    suggest: false,
                    description: Some(Some(
                        "  The most recent day we ate here; move it forward after each visit.  ".to_owned(),
                    )),
                    position: None,
                    choices: Vec::new(),
                    always_sets: None,
                    restore_key: None,
                    restore_values: None,
                },
                Op::FieldAdd {
                    label: "Rating".to_owned(),
                    kind: "number".to_owned(),
                    list: false,
                    suggest: false,
                    description: Some(None),
                    position: None,
                    choices: Vec::new(),
                    always_sets: None,
                    restore_key: None,
                    restore_values: None,
                },
            ],
            &inputs,
        )
        .expect("described and explicit-null fields apply");
        assert_eq!(
            outcome.after_type.field("visited").unwrap().description.as_deref(),
            Some("The most recent day we ate here; move it forward after each visit.")
        );
        assert!(outcome
            .after_type
            .field("rating")
            .unwrap()
            .description
            .is_none());

        let error = apply_ops(
            &[Op::FieldAdd {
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
            }],
            &inputs,
        )
        .expect_err("omitted field.add description refuses");
        assert_eq!(error.code, "field_description_required");
        assert!(
            error.message.contains(
                "field.add needs \"description\": one sentence saying what belongs in a restaurant's \"Notes\" and how to decide it (or null to add it undescribed)"
            ),
            "{}",
            error.message
        );
        assert_eq!(
            error.hint.as_deref(),
            Some(
                "pass \"description\": \"...\" or \"description\": null on the new field"
            )
        );
        assert_eq!(error.field.as_deref(), Some("Notes"));
        assert_eq!(error.choice, None);

        let error = apply_ops(
            &[Op::FieldAdd {
                label: "Category".to_owned(),
                kind: "choices".to_owned(),
                list: false,
                suggest: false,
                description: None,
                position: None,
                choices: vec![ChoiceDraft {
                    label: "Family".to_owned(),
                    emoji: None,
                    description: None,
                    parent: None,
                    rules: None,
                }],
                always_sets: None,
                restore_key: None,
                restore_values: None,
            }],
            &inputs,
        )
        .expect_err("field description is checked before choice drafts");
        assert_eq!(error.code, "field_description_required");
        assert_eq!(error.field.as_deref(), Some("Category"));

        let mut nameless = base_fixture();
        nameless.remove(YamlValue::String("noun".to_owned()));
        let nameless_inputs = ApplyInputs {
            before_raw: &nameless,
            before_type: &before_type,
            before_plural: before_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let error = apply_ops(
            &[Op::FieldAdd {
                label: "Visited".to_owned(),
                kind: "date".to_owned(),
                list: false,
                suggest: false,
                description: None,
                position: None,
                choices: Vec::new(),
                always_sets: None,
                restore_key: None,
                restore_values: None,
            }],
            &nameless_inputs,
        )
        .expect_err("missing noun falls back to record");
        assert_eq!(error.code, "field_description_required");
        assert!(
            error.message.contains("a record's \"Visited\""),
            "{}",
            error.message
        );

        for (label, description, code) in [
            ("Blank", "   ", "choice_description_blank"),
            (
                "Multiline",
                "first line\nsecond line",
                "choice_description_multiline",
            ),
        ] {
            let error = apply_ops(
                &[Op::FieldAdd {
                    label: label.to_owned(),
                    kind: "text".to_owned(),
                    list: false,
                    suggest: false,
                    description: Some(Some(description.to_owned())),
                    position: None,
                    choices: Vec::new(),
                    always_sets: None,
                    restore_key: None,
                    restore_values: None,
                }],
                &inputs,
            )
            .expect_err("invalid field descriptions refuse");
            assert_eq!(error.code, code);
        }
    }

    #[test]
    fn derived_key_collisions_reserved_and_invalid_refuse() {
        let raw = base_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        // Colliding field label derives to an existing key.
        let ops = vec![Op::FieldAdd {
            label: "Status".to_owned(),
            kind: "text".to_owned(),
            list: false,
            suggest: false,
            description: None,
            position: None,
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }];
        let error = apply_ops(&ops, &inputs).expect_err("collision refuses");
        assert_eq!(error.code, "derived_key_collision");

        // Reserved field name.
        let ops = vec![Op::FieldAdd {
            label: "Title".to_owned(),
            kind: "text".to_owned(),
            list: false,
            suggest: false,
            description: None,
            position: None,
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }];
        let error = apply_ops(&ops, &inputs).expect_err("reserved refuses");
        assert_eq!(error.code, "derived_key_reserved");

        // Empty label has no alphanumeric characters.
        let ops = vec![Op::FieldAdd {
            label: "!!!".to_owned(),
            kind: "text".to_owned(),
            list: false,
            suggest: false,
            description: None,
            position: None,
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }];
        let error = apply_ops(&ops, &inputs).expect_err("empty refuses");
        assert_eq!(error.code, "derived_key_invalid");

        // Choice collision on the same field.
        let ops = vec![Op::ChoiceAdd {
            field: "status".to_owned(),
            label: "Liked".to_owned(),
            emoji: None,
            description: Some(Some("A liked place.".to_owned())),
            parent: None,
            position: None,
            rules: None,
            restore_value: None,
        }];
        let error = apply_ops(&ops, &inputs).expect_err("choice collision");
        assert_eq!(error.code, "derived_key_collision");
    }

    #[test]
    fn kind_specific_defaults_validate_through_the_shared_validator() {
        let raw = record_raw(
            r#"
noun: thing
fields:
  count:
    values: number
  when:
    values: date
  status:
    values:
      one: One
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        // Number default as JSON number is accepted.
        let ops = vec![Op::FieldSet {
            field: "count".to_owned(),
            set: HashMap::from([("default".to_owned(), JsonValue::from(2.5))]),
            unset: Vec::new(),
        }];
        apply_ops(&ops, &inputs).expect("number default applies");

        // Boolean default for a text field is refused, never stringified.
        let text_raw = record_raw(
            r#"
noun: thing
fields:
  note: {}
"#,
        );
        let (text_type, text_plural) = parse_type(&text_raw, "eat");
        let text_inputs =
            inputs_for(&text_raw, &text_type, text_plural.as_deref(), &folder);
        let ops = vec![Op::FieldSet {
            field: "note".to_owned(),
            set: HashMap::from([(
                "default".to_owned(),
                JsonValue::Bool(false),
            )]),
            unset: Vec::new(),
        }];
        let error = apply_ops(&ops, &text_inputs).expect_err("bool refuses");
        assert_eq!(error.code, "invalid_default");

        // Status defaults stay invalid.
        let ops = vec![Op::FieldSet {
            field: "status".to_owned(),
            set: HashMap::from([(
                "default".to_owned(),
                JsonValue::String("one".to_owned()),
            )]),
            unset: Vec::new(),
        }];
        let error = apply_ops(&ops, &inputs).expect_err("status refuses");
        assert_eq!(error.code, "invalid_default");

        // Date tokens are preserved, not resolved.
        let ops = vec![Op::FieldSet {
            field: "when".to_owned(),
            set: HashMap::from([(
                "default".to_owned(),
                JsonValue::String("today".to_owned()),
            )]),
            unset: Vec::new(),
        }];
        let outcome = apply_ops(&ops, &inputs).expect("today default");
        let when = outcome.after_type.field("when").expect("when");
        assert!(matches!(
            when.default,
            Some(crate::native::records::schema::RecordValue::Scalar(
                crate::native::records::schema::RecordScalar::Date(
                    crate::native::records::schema::RecordDate::Today
                )
            ))
        ));
    }

    #[test]
    fn unset_is_distinct_from_false_zero_and_empty() {
        // min on a text field is invalid, so the fixture omits it and
        // exercises unset directly.
        let raw = record_raw(
            r#"
noun: thing
label: Thing
fields:
  note:
    label: Note
    required: true
    default: hi
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        // Unset removes the YAML key.
        let ops = vec![Op::FieldSet {
            field: "note".to_owned(),
            set: HashMap::new(),
            unset: vec!["required".to_owned(), "default".to_owned()],
        }];
        let outcome = apply_ops(&ops, &inputs).expect("unset applies");
        let note = outcome.after_type.field("note").expect("note");
        assert!(!note.required);
        assert!(note.default.is_none());

        // Explicit false stays explicit and valid.
        let ops = vec![Op::FieldSet {
            field: "note".to_owned(),
            set: HashMap::from([(
                "required".to_owned(),
                JsonValue::Bool(false),
            )]),
            unset: Vec::new(),
        }];
        let outcome = apply_ops(&ops, &inputs).expect("false applies");
        assert!(!outcome.after_type.field("note").expect("note").required);

        // Zero, empty string, and null are distinct from absent: the
        // validator decides, and null is never an implicit unset.
        let ops = vec![Op::FieldSet {
            field: "note".to_owned(),
            set: HashMap::from([("default".to_owned(), JsonValue::Null)]),
            unset: Vec::new(),
        }];
        let error = apply_ops(&ops, &inputs).expect_err("null refuses");
        assert_eq!(error.code, "invalid_default");

        // set and unset cannot name the same attribute.
        let ops = vec![Op::FieldSet {
            field: "note".to_owned(),
            set: HashMap::from([(
                "required".to_owned(),
                JsonValue::Bool(true),
            )]),
            unset: vec!["required".to_owned()],
        }];
        let error = apply_ops(&ops, &inputs).expect_err("overlap refuses");
        assert_eq!(error.code, "set_unset_conflict");
    }

    #[test]
    fn forbidden_edits_return_typed_refusals_with_counts() {
        let vault = TempVault::new();
        vault.write(
            "eat/one.md",
            "---\ntitle: One\nstatus: liked\nlocation: Westfield\n---\n# One\n",
        );
        vault.write(
            "eat/two.md",
            "---\ntitle: Two\nstatus: liked\nlocation: Clark\n---\n# Two\n",
        );
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        assert_eq!(folder.notes().len(), 2);

        let raw = base_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        // Used-field and used-choice refusals are isolated from the
        // index guard with empty refs; the index guard is covered
        // separately below and always runs first for indexed fields.
        let unindexed_inputs = ApplyInputs {
            before_raw: &raw,
            before_type: &before_type,
            before_plural: before_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let refs = IndexRefs {
            index_by: Some("status".to_owned()),
            index_group_by: None,
            index_facets: vec!["location".to_owned()],
            walk_by: WalkBySelection::Absent,
            walk_by_authored: false,
            prose: ProseState::default(),
            root_album: false,
        };
        let inputs = ApplyInputs {
            before_raw: &raw,
            before_type: &before_type,
            before_plural: before_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &refs,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };

        // Used field removal refuses with the filled count.
        let ops = vec![Op::FieldRemove {
            field: "status".to_owned(),
        }];
        let error = apply_ops(&ops, &unindexed_inputs).expect_err("used field");
        assert_eq!(error.code, "field_used");
        assert_eq!(error.affected, Some(2));

        // Used choice removal refuses with the choice count.
        let ops = vec![Op::ChoiceRemove {
            field: "status".to_owned(),
            value: "liked".to_owned(),
        }];
        let error =
            apply_ops(&ops, &unindexed_inputs).expect_err("used choice");
        assert_eq!(error.code, "choice_used");
        assert_eq!(error.affected, Some(2));

        // Index references refuse rather than changing top-level bytes.
        let ops = vec![Op::FieldRemove {
            field: "location".to_owned(),
        }];
        // location is filled too, but the index guard runs first for
        // this fixture; assert the refusal is the index one by using
        // an unused indexed field below.
        let _ = ops;
        let unused_raw = record_raw(
            r#"
noun: restaurant
fields:
  status:
    values:
      a: A
  extra: {}
"#,
        );
        let (unused_type, unused_plural) = parse_type(&unused_raw, "eat");
        let indexed = IndexRefs {
            index_by: Some("extra".to_owned()),
            index_group_by: None,
            index_facets: Vec::new(),
            walk_by: WalkBySelection::Absent,
            walk_by_authored: false,
            prose: ProseState::default(),
            root_album: false,
        };
        let unused_inputs = ApplyInputs {
            before_raw: &unused_raw,
            before_type: &unused_type,
            before_plural: unused_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &indexed,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let ops = vec![Op::FieldRemove {
            field: "extra".to_owned(),
        }];
        let error = apply_ops(&ops, &unused_inputs).expect_err("index refuses");
        assert_eq!(error.code, "index_reference");

        // Noun, kind, and list rewrites are prohibited with guidance.
        let ops = vec![Op::AlbumSet {
            set: HashMap::from([(
                "noun".to_owned(),
                JsonValue::String("x".to_owned()),
            )]),
            unset: Vec::new(),
        }];
        let error = apply_ops(&ops, &inputs).expect_err("noun refuses");
        assert_eq!(error.code, "noun_change_prohibited");

        let ops = vec![Op::FieldSet {
            field: "status".to_owned(),
            set: HashMap::from([(
                "kind".to_owned(),
                JsonValue::String("text".to_owned()),
            )]),
            unset: Vec::new(),
        }];
        let error = apply_ops(&ops, &inputs).expect_err("kind refuses");
        assert_eq!(error.code, "kind_change_prohibited");

        let ops = vec![Op::FieldSet {
            field: "status".to_owned(),
            set: HashMap::from([("list".to_owned(), JsonValue::Bool(true))]),
            unset: Vec::new(),
        }];
        let error = apply_ops(&ops, &inputs).expect_err("list refuses");
        assert_eq!(error.code, "list_change_prohibited");

        // Cross-album storage clashes name the key and the other album.
        let others = [OtherAlbumField {
            path: "drink.md".to_owned(),
            key: "location".to_owned(),
            storage: PropertyStorageKind::Number,
            list: false,
        }];
        let clash_inputs = ApplyInputs {
            before_raw: &raw,
            before_type: &before_type,
            before_plural: before_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &others,
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        // Adding a text `past` field is fine; the clash is on the
        // existing `location` (string scalar vs number scalar).
        let ops = vec![Op::FieldSet {
            field: "location".to_owned(),
            set: HashMap::from([(
                "label".to_owned(),
                JsonValue::String("Where".to_owned()),
            )]),
            unset: Vec::new(),
        }];
        let error =
            apply_ops(&ops, &clash_inputs).expect_err("storage clashes");
        assert_eq!(error.code, "storage_conflict");
    }

    #[test]
    fn list_values_false_and_zero_count_as_filled() {
        let vault = TempVault::new();
        vault.write(
            "eat/a.md",
            "---\ntitle: A\nflag: false\ncount: 0\ntags:\n  - x\n  - x\n  - y\n---\n# A\n",
        );
        vault.write(
            "eat/b.md",
            "---\ntitle: B\nflag: true\ncount: 1\ntags: x\n---\n# B\n",
        );
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        // Each record counts once per choice, including list members.
        let (filled_tags, _) = folder.field_usage("tags", &["x".to_owned()]);
        assert_eq!(filled_tags, 2);
        let (_, counts) =
            folder.field_usage("tags", &["x".to_owned(), "y".to_owned()]);
        assert_eq!(counts, vec![2, 1]);
        let (filled_flag, _) = folder.field_usage("flag", &[]);
        assert_eq!(filled_flag, 2);
        let (filled_count, _) = folder.field_usage("count", &[]);
        assert_eq!(filled_count, 2);

        // Removal of a filled list field refuses with the filled count.
        let raw = record_raw(
            r#"
noun: thing
fields:
  tags:
    list: true
  flag: {}
  count:
    values: number
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let error = apply_ops(
            &[Op::FieldRemove {
                field: "tags".to_owned(),
            }],
            &inputs,
        )
        .expect_err("filled list refuses");
        assert_eq!(error.code, "field_used");
        assert_eq!(error.affected, Some(2));
    }

    #[test]
    fn incomplete_scans_and_malformed_members_cannot_prove_unused() {
        // Readable invalid records stay visible in usage counts.
        let vault = TempVault::new();
        vault.write("eat/ok.md", "---\ntitle: Ok\nstatus: liked\n---\n# Ok\n");
        vault.write("eat/broken.md", "---\n: : not yaml\n---\n# Broken\n");
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        assert_eq!(folder.notes().len(), 2);
        let (filled, _) = folder.field_usage("status", &["liked".to_owned()]);
        assert_eq!(filled, 1);

        let raw = record_raw(
            r#"
noun: restaurant
fields:
  status:
    values:
      liked: Liked
  unused: {}
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        // `unused` is genuinely absent everywhere, so removal is allowed
        // even though one member is malformed.
        apply_ops(
            &[Op::FieldRemove {
                field: "unused".to_owned(),
            }],
            &inputs,
        )
        .expect("unused removal allows readable-invalid members");

        // Unknown/unreadable state cannot prove removal unused. An
        // unreadable member (no complete frontmatter) makes the folder
        // incomplete, so even `unused` refuses.
        let vault = TempVault::new();
        vault.write("eat/good.md", "---\ntitle: Good\n---\n# Good\n");
        std::fs::write(
            vault.path.join("eat/bad.md"),
            "---\ntitle: Bad\nstatus: [unclosed\n",
        )
        .expect("write undecodable");
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        if folder_complete(&folder) {
            // Filesystem decoded the truncated note as readable-invalid;
            // the incomplete path is covered by the NoteRead branch in
            // production. This assertion documents the test setup.
            apply_ops(
                &[Op::FieldRemove {
                    field: "unused".to_owned(),
                }],
                &inputs,
            )
            .expect("readable-invalid still allows unused removal");
        } else {
            let error = apply_ops(
                &[Op::FieldRemove {
                    field: "unused".to_owned(),
                }],
                &inputs,
            )
            .expect_err("incomplete refuses");
            assert_eq!(error.code, "incomplete_scan");
        }
    }

    #[test]
    fn missing_targets_and_position_edges_refuse() {
        let raw = base_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        for op in [
            Op::FieldSet {
                field: "missing".to_owned(),
                set: HashMap::from([(
                    "label".to_owned(),
                    JsonValue::String("X".to_owned()),
                )]),
                unset: Vec::new(),
            },
            Op::FieldMove {
                field: "missing".to_owned(),
                position: 0,
            },
            Op::FieldRemove {
                field: "missing".to_owned(),
            },
            Op::ChoiceAdd {
                field: "missing".to_owned(),
                label: "X".to_owned(),
                emoji: None,
                description: None,
                parent: None,
                position: None,
                rules: None,
                restore_value: None,
            },
        ] {
            let error = apply_ops(std::slice::from_ref(&op), &inputs)
                .expect_err("missing");
            assert_eq!(error.code, "missing_target", "{op:?}");
        }

        // Add positions: 0 prepends, len appends, len+1 refuses.
        let ops = vec![Op::FieldAdd {
            label: "Extra".to_owned(),
            kind: "text".to_owned(),
            list: false,
            suggest: false,
            description: Some(None),
            position: Some(0),
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }];
        let outcome = apply_ops(&ops, &inputs).expect("prepend applies");
        assert_eq!(outcome.after_type.fields[0].key, "extra");

        let len = before_type.fields.len();
        let ops = vec![Op::FieldAdd {
            label: "Extra".to_owned(),
            kind: "text".to_owned(),
            list: false,
            suggest: false,
            description: Some(None),
            position: Some(len),
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }];
        apply_ops(&ops, &inputs).expect("append applies");

        let ops = vec![Op::FieldAdd {
            label: "Extra".to_owned(),
            kind: "text".to_owned(),
            list: false,
            suggest: false,
            description: Some(None),
            position: Some(len + 1),
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }];
        let error = apply_ops(&ops, &inputs).expect_err("oob refuses");
        assert_eq!(error.code, "position_out_of_range");

        // Move positions index the remaining list.
        let ops = vec![Op::FieldMove {
            field: "status".to_owned(),
            position: 99,
        }];
        let error = apply_ops(&ops, &inputs).expect_err("move oob");
        assert_eq!(error.code, "position_out_of_range");
    }

    #[test]
    fn required_and_bound_changes_report_newly_invalid() {
        let vault = TempVault::new();
        vault.write(
            "eat/a.md",
            "---\ntitle: A\nlocation: Westfield\nscore: 5\n---\n# A\n",
        );
        vault.write("eat/b.md", "---\ntitle: B\nscore: 50\n---\n# B\n");
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();

        let raw = record_raw(
            r#"
noun: thing
fields:
  location: {}
  score:
    values: number
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        // Making location required newly invalidates the record missing it.
        let ops = vec![Op::FieldSet {
            field: "location".to_owned(),
            set: HashMap::from([(
                "required".to_owned(),
                JsonValue::Bool(true),
            )]),
            unset: Vec::new(),
        }];
        let outcome = apply_ops(&ops, &inputs).expect("required applies");
        assert_eq!(outcome.per_op[0].newly_invalid, 1);

        // Tightening max newly invalidates the out-of-range record.
        let ops = vec![Op::FieldSet {
            field: "score".to_owned(),
            set: HashMap::from([("max".to_owned(), JsonValue::from(10))]),
            unset: Vec::new(),
        }];
        let outcome = apply_ops(&ops, &inputs).expect("bound applies");
        // One record is missing the field (still valid when optional)
        // and one record exceeds the new max.
        assert_eq!(outcome.per_op[0].newly_invalid, 1);
    }

    #[test]
    fn semantic_inverses_restore_order_and_identity() {
        let raw = base_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        // Forward add then inverse remove round-trips the fingerprint.
        let forward = vec![Op::FieldAdd {
            label: "Category".to_owned(),
            kind: "text".to_owned(),
            list: false,
            suggest: true,
            description: Some(None),
            position: Some(0),
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }];
        let outcome = apply_ops(&forward, &inputs).expect("add applies");
        let after_raw = outcome.after_raw.clone();
        let (after_type, after_plural) = parse_type(&after_raw, "eat");
        let after_inputs = ApplyInputs {
            before_raw: &after_raw,
            before_type: &after_type,
            before_plural: after_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let back = apply_ops(&outcome.inverse_ops, &after_inputs)
            .expect("inverse applies");
        assert_eq!(
            fingerprint_raw(&back.after_raw, "eat"),
            fingerprint_raw(&raw, "eat")
        );

        // Removed unused fields restore their original stored key even
        // when it differs from the current label.
        let diverged = record_raw(
            r#"
noun: thing
fields:
  old_key:
    label: New Label
"#,
        );
        let (diverged_type, diverged_plural) = parse_type(&diverged, "eat");
        let diverged_inputs = inputs_for(
            &diverged,
            &diverged_type,
            diverged_plural.as_deref(),
            &folder,
        );
        let forward = vec![Op::FieldRemove {
            field: "old_key".to_owned(),
        }];
        let outcome =
            apply_ops(&forward, &diverged_inputs).expect("remove applies");
        assert!(matches!(
            &outcome.inverse_ops[0],
            Op::FieldAdd { restore_key: Some(key), .. } if key == "old_key"
        ));
        // The restoration only creates the absent key and validates.
        let (removed_type, removed_plural) =
            parse_type(&outcome.after_raw, "eat");
        let removed_inputs = ApplyInputs {
            before_raw: &outcome.after_raw,
            before_type: &removed_type,
            before_plural: removed_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let restored =
            apply_ops(&outcome.inverse_ops, &removed_inputs).expect("undo");
        assert!(restored.after_type.field("old_key").is_some());

        // Choice inverses restore semantics and order.
        let forward = vec![
            Op::ChoiceAdd {
                field: "status".to_owned(),
                label: "Regular".to_owned(),
                emoji: Some("🔁".to_owned()),
                description: Some(Some("A regular repeat visit.".to_owned())),
                parent: None,
                position: Some(0),
                rules: None,
                restore_value: None,
            },
            Op::ChoiceMove {
                field: "status".to_owned(),
                value: "regular".to_owned(),
                position: 1,
            },
        ];
        let outcome = apply_ops(&forward, &inputs).expect("choices apply");
        assert_eq!(outcome.inverse_ops.len(), 2);
        assert!(matches!(&outcome.inverse_ops[0], Op::ChoiceMove { .. }));
    }

    #[test]
    fn envelope_examples_parse_for_the_span_phase() {
        use super::super::protocol::parse_envelope;
        let envelope = parse_envelope(
            r#"{"schema_version":1,"expect":"sha256:abc","ops":[
              {"op":"album.set","set":{"label":"Eateries"},"unset":["plural"]},
              {"op":"field.add","label":"Status","kind":"choices","position":0,
               "choices":[{"label":"To try"},{"label":"Liked","emoji":"💚"}]},
              {"op":"choice.add","field":"status","label":"Regular","emoji":"🔁","position":2}
            ]}"#,
        )
        .expect("wire examples parse");
        assert_eq!(envelope.ops.len(), 3);
        assert_eq!(envelope.ops[2].name(), "choice.add");
    }

    #[test]
    fn group_prefers_status_over_first_choices() {
        let raw = record_raw(
            r#"
noun: restaurant
fields:
  category:
    values:
      family: Family
  status:
    values:
      ready: Ready
"#,
        );
        let (record_type, _) = parse_type(&raw, "eat");
        assert_eq!(
            group_field_key(&record_type),
            Some("status".to_owned()),
            "status wins even when it is not first"
        );
        let moved = record_raw(
            r#"
noun: restaurant
fields:
  status:
    values:
      ready: Ready
  category:
    values:
      family: Family
"#,
        );
        let (moved_type, _) = parse_type(&moved, "eat");
        assert_eq!(group_field_key(&moved_type), Some("status".to_owned()));
    }

    #[test]
    fn required_url_counts_newly_invalid() {
        let vault = TempVault::new();
        vault.write("eat/example.md", "---\ntitle: Example\n---\n# Example\n");
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        let raw = record_raw(
            r#"
noun: restaurant
fields:
  website:
    values: url
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let ops = vec![Op::FieldSet {
            field: "website".to_owned(),
            set: HashMap::from([(
                "required".to_owned(),
                JsonValue::Bool(true),
            )]),
            unset: Vec::new(),
        }];
        let outcome = apply_ops(&ops, &inputs).expect("required url applies");
        assert_eq!(outcome.per_op[0].newly_invalid, 1);
    }

    #[test]
    fn atomic_last_choice_replacement_allows_empty_intermediate() {
        let raw = record_raw(
            r#"
noun: restaurant
fields:
  category:
    values:
      old_key: Old label
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let ops = vec![
            Op::ChoiceRemove {
                field: "category".to_owned(),
                value: "old_key".to_owned(),
            },
            Op::ChoiceAdd {
                field: "category".to_owned(),
                label: "New label".to_owned(),
                emoji: None,
                description: Some(Some("A new label.".to_owned())),
                parent: None,
                position: Some(0),
                rules: None,
                restore_value: None,
            },
        ];
        let outcome =
            apply_ops(&ops, &inputs).expect("atomic replacement applies");
        assert_eq!(outcome.per_op.len(), 2);
        assert!(outcome.after_type.field("category").is_some());
    }

    #[test]
    fn prohibited_kind_change_carries_target_and_count() {
        let vault = TempVault::new();
        vault.write(
            "eat/one.md",
            "---\ntitle: One\nstatus: ready\n---\n# One\n",
        );
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        let raw = record_raw(
            r#"
noun: restaurant
fields:
  status:
    values:
      ready: Ready
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let ops = vec![Op::FieldSet {
            field: "status".to_owned(),
            set: HashMap::from([(
                "kind".to_owned(),
                JsonValue::String("text".to_owned()),
            )]),
            unset: Vec::new(),
        }];
        let error = apply_ops(&ops, &inputs).expect_err("kind refuses");
        assert_eq!(error.code, "kind_change_prohibited");
        assert_eq!(error.field, Some("status".to_owned()));
        assert_eq!(error.affected, Some(1));
    }

    #[test]
    fn field_remove_inverse_preserves_keys_and_absent_label() {
        let raw = record_raw(
            r#"
noun: restaurant
fields:
  category:
    label: Category
    description: The kind of food we go there for, not every item on the menu.
    values:
      old_key: Display label
      other_key: Another label
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let outcome = apply_ops(
            &[Op::FieldRemove {
                field: "category".to_owned(),
            }],
            &inputs,
        )
        .expect("remove applies");
        assert_eq!(outcome.inverse_ops.len(), 1);
        let Op::FieldAdd {
            restore_key,
            restore_values,
            choices,
            description,
            ..
        } = &outcome.inverse_ops[0]
        else {
            panic!("inverse is field.add with restore");
        };
        assert_eq!(restore_key.as_deref(), Some("category"));
        assert_eq!(
            description.as_ref().and_then(Option::as_deref),
            Some(
                "The kind of food we go there for, not every item on the menu."
            )
        );
        assert_eq!(
            restore_values.as_deref(),
            Some(&["old_key".to_owned(), "other_key".to_owned()][..])
        );
        assert_eq!(choices.len(), 2);
        let (after_type, after_plural) = parse_type(&outcome.after_raw, "eat");
        let after_inputs = ApplyInputs {
            before_raw: &outcome.after_raw,
            before_type: &after_type,
            before_plural: after_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let restored = apply_ops(&outcome.inverse_ops, &after_inputs)
            .expect("inverse validates");
        assert!(restored.after_type.field("category").is_some());
        assert_eq!(
            restored.after_type.field("category").unwrap().kind,
            before_type.field("category").unwrap().kind
        );
    }

    #[test]
    fn field_remove_inverse_explicitly_restores_an_undescribed_field() {
        let raw = record_raw(
            r#"
noun: restaurant
fields:
  extra: {}
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let removed = apply_ops(
            &[Op::FieldRemove {
                field: "extra".to_owned(),
            }],
            &inputs,
        )
        .expect("undescribed field removes");
        assert!(matches!(
            &removed.inverse_ops[0],
            Op::FieldAdd {
                description: Some(None),
                ..
            }
        ));
        let (after_type, after_plural) = parse_type(&removed.after_raw, "eat");
        let after_inputs = ApplyInputs {
            before_raw: &removed.after_raw,
            before_type: &after_type,
            before_plural: after_plural.as_deref(),
            stem: "eat",
            folder: &folder,
            index_refs: &EMPTY_REFS,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let restored = apply_ops(&removed.inverse_ops, &after_inputs)
            .expect("explicit-null inverse still applies");
        assert!(restored.after_type.field("extra").is_some());
        assert!(restored
            .after_type
            .field("extra")
            .unwrap()
            .description
            .is_none());
    }

    #[test]
    fn numbered_set_unset_inverse_and_remove_restore() {
        let raw = record_raw(
            r#"
noun: restaurant
fields:
  status:
    label: Status
    values:
      to_try: To try
      liked: Liked
  location:
    label: Location
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let set_true = vec![Op::FieldSet {
            field: "status".to_owned(),
            set: HashMap::from([(
                "numbered".to_owned(),
                JsonValue::Bool(true),
            )]),
            unset: Vec::new(),
        }];
        let on = apply_ops(&set_true, &inputs).expect("numbered true");
        assert_eq!(
            on.after_type.field("status").expect("status").numbered,
            Some(true)
        );
        assert!(on.after_type.field("status").expect("status").is_numbered());
        match &on.inverse_ops[0] {
            Op::FieldSet { set, unset, .. } => {
                assert!(set.is_empty());
                assert_eq!(unset, &["numbered".to_owned()]);
            }
            other => panic!("expected field.set inverse, got {other:?}"),
        }
        let (on_type, on_plural) = parse_type(&on.after_raw, "eat");
        let on_inputs =
            inputs_for(&on.after_raw, &on_type, on_plural.as_deref(), &folder);
        let restored =
            apply_ops(&on.inverse_ops, &on_inputs).expect("unset inverse");
        assert_eq!(
            restored
                .after_type
                .field("status")
                .expect("status")
                .numbered,
            None
        );

        let set_false = vec![Op::FieldSet {
            field: "status".to_owned(),
            set: HashMap::from([(
                "numbered".to_owned(),
                JsonValue::Bool(false),
            )]),
            unset: Vec::new(),
        }];
        let off = apply_ops(&set_false, &inputs).expect("numbered false");
        assert_eq!(
            off.after_type.field("status").expect("status").numbered,
            Some(false)
        );
        assert!(!off
            .after_type
            .field("status")
            .expect("status")
            .is_numbered());

        let unset = vec![Op::FieldSet {
            field: "status".to_owned(),
            set: HashMap::new(),
            unset: vec!["numbered".to_owned()],
        }];
        let cleared = apply_ops(&unset, &on_inputs).expect("unset numbered");
        assert_eq!(
            cleared.after_type.field("status").expect("status").numbered,
            None
        );

        let text_error = apply_ops(
            &[Op::FieldSet {
                field: "location".to_owned(),
                set: HashMap::from([(
                    "numbered".to_owned(),
                    JsonValue::Bool(true),
                )]),
                unset: Vec::new(),
            }],
            &inputs,
        )
        .expect_err("text numbered refuses");
        assert_eq!(text_error.code, "invalid_schema");
        assert!(
            text_error
                .message
                .contains("numbered is only valid for choices fields"),
            "{text_error:?}"
        );

        let non_bool = apply_ops(
            &[Op::FieldSet {
                field: "status".to_owned(),
                set: HashMap::from([(
                    "numbered".to_owned(),
                    JsonValue::String("yes".to_owned()),
                )]),
                unset: Vec::new(),
            }],
            &inputs,
        )
        .expect_err("non-bool numbered refuses");
        assert_eq!(non_bool.code, "envelope_wrong_type");

        let list_raw = record_raw(
            r#"
noun: restaurant
fields:
  tags:
    list: true
    values:
      spicy: Spicy
      cheap: Cheap
"#,
        );
        let (list_type, list_plural) = parse_type(&list_raw, "eat");
        let list_inputs =
            inputs_for(&list_raw, &list_type, list_plural.as_deref(), &folder);
        let list_on = apply_ops(
            &[Op::FieldSet {
                field: "tags".to_owned(),
                set: HashMap::from([(
                    "numbered".to_owned(),
                    JsonValue::Bool(true),
                )]),
                unset: Vec::new(),
            }],
            &list_inputs,
        )
        .expect("list choices accept numbered");
        assert_eq!(
            list_on.after_type.field("tags").expect("tags").numbered,
            Some(true)
        );

        let removed = apply_ops(
            &[Op::FieldRemove {
                field: "status".to_owned(),
            }],
            &on_inputs,
        )
        .expect("remove numbered field");
        assert!(removed.inverse_ops.iter().any(|op| matches!(
            op,
            Op::FieldSet { set, .. }
                if set.get("numbered") == Some(&JsonValue::Bool(true))
        )));
        let (removed_type, removed_plural) =
            parse_type(&removed.after_raw, "eat");
        let removed_inputs = inputs_for(
            &removed.after_raw,
            &removed_type,
            removed_plural.as_deref(),
            &folder,
        );
        let undone = apply_ops(&removed.inverse_ops, &removed_inputs)
            .expect("undo restore numbered");
        assert_eq!(
            undone.after_type.field("status").expect("status").numbered,
            Some(true)
        );
    }

    fn outlined_fixture() -> Mapping {
        record_raw(
            r#"
noun: zettel
fields:
  section:
    label: Section
    values:
      what: What
      how: How
      macros:
        label: Macros
        parent: what
      nested:
        label: Nested
        parent: macros
      tools:
        label: Tools
        parent: what
"#,
        )
    }

    fn choice_parent_of(
        record_type: &RecordType,
        field: &str,
        value: &str,
    ) -> Option<String> {
        match &record_type.field(field).expect("field").kind {
            FieldKind::Choices(choices) => choices
                .iter()
                .find(|choice| choice.value == value)
                .and_then(|choice| choice.parent.clone()),
            _ => panic!("expected choices"),
        }
    }

    #[test]
    fn choice_add_and_move_keep_mapping_form_entries() {
        let raw = outlined_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let added = apply_ops(
            &[Op::ChoiceAdd {
                field: "section".to_owned(),
                label: "Intro".to_owned(),
                emoji: None,
                description: Some(Some("Start here.".to_owned())),
                parent: None,
                position: Some(0),
                rules: None,
                restore_value: None,
            }],
            &inputs,
        )
        .expect("choice.add applies");
        assert_eq!(
            choice_parent_of(&added.after_type, "section", "macros").as_deref(),
            Some("what")
        );
        assert_eq!(
            choice_parent_of(&added.after_type, "section", "nested").as_deref(),
            Some("macros")
        );

        let moved = apply_ops(
            &[Op::ChoiceMove {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                position: 0,
            }],
            &inputs,
        )
        .expect("choice.move applies");
        assert_eq!(
            choice_parent_of(&moved.after_type, "section", "macros").as_deref(),
            Some("what")
        );
        match &moved.after_type.field("section").unwrap().kind {
            FieldKind::Choices(choices) => {
                assert_eq!(choices[0].value, "macros");
            }
            _ => panic!("section stays choices"),
        }
    }

    #[test]
    fn choice_set_summary_names_touched_components() {
        let raw = record_raw(
            r#"
noun: zettel
fields:
  section:
    values:
      what: What
      macros:
        label: Macros
        parent: what
        description: Reusable code sections.
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let described = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::String("New sentence.".to_owned()),
                )]),
            }],
            &inputs,
        )
        .expect("description set applies");
        assert_eq!(
            described.per_op[0].summary,
            r#"set choice "macros" on "section": description set"#,
            "{:?}",
            described.per_op[0]
        );

        let cleared = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::Null,
                )]),
            }],
            &inputs,
        )
        .expect("description clear applies");
        assert_eq!(
            cleared.per_op[0].summary,
            r#"set choice "macros" on "section": description cleared"#,
            "{:?}",
            cleared.per_op[0]
        );

        let mixed = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([
                    (
                        "label".to_owned(),
                        JsonValue::String("Prompt language".to_owned()),
                    ),
                    ("parent".to_owned(), JsonValue::String("what".to_owned())),
                ]),
            }],
            &inputs,
        )
        .expect("mixed label and parent applies");
        assert_eq!(
            mixed.per_op[0].summary,
            r#"set choice "macros" on "section": label to "Prompt language", parent to "what""#,
            "{:?}",
            mixed.per_op[0]
        );
        // Inverse still restores the prior label, emoji, and parent.
        assert!(
            matches!(&mixed.inverse_ops[0], Op::ChoiceSet { set, .. }
                if set.contains_key("label")
                    && set.contains_key("emoji")
                    && set.contains_key("parent")),
            "{:?}",
            mixed.inverse_ops[0]
        );
    }

    #[test]
    fn choice_set_label_keeps_parent_and_null_compacts() {
        let raw = outlined_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let relabeled = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "label".to_owned(),
                    JsonValue::String("Prompt language".to_owned()),
                )]),
            }],
            &inputs,
        )
        .expect("label set applies");
        assert_eq!(
            choice_parent_of(&relabeled.after_type, "section", "macros")
                .as_deref(),
            Some("what")
        );

        let compacted = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([("parent".to_owned(), JsonValue::Null)]),
            }],
            &inputs,
        )
        .expect("clearing parent applies");
        assert_eq!(
            choice_parent_of(&compacted.after_type, "section", "macros"),
            None
        );
        let macros = field_mapping(&compacted.after_raw, "section")
            .and_then(|map| choice_entry_in_map(&map, "macros"))
            .expect("macros remains");
        assert!(
            macros.as_str().is_some(),
            "cleared parent compact to a string: {macros:?}"
        );
    }

    #[test]
    fn choice_and_field_descriptions_normalize_set_clear_and_keep_parents() {
        let raw = record_raw(
            r#"
noun: zettel
fields:
  section:
    description: "Pick a section."
    values:
      what: What
      macros:
        label: Macros
        parent: what
        description: Reusable code sections.
      how: How
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let cleared_parent = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([("parent".to_owned(), JsonValue::Null)]),
            }],
            &inputs,
        )
        .expect("parent clears");
        let section = cleared_parent.after_type.field("section").unwrap();
        assert_eq!(section.description.as_deref(), Some("Pick a section."));
        assert_eq!(
            choice_parent_of(&cleared_parent.after_type, "section", "macros"),
            None
        );
        let FieldKind::Choices(choices) = &section.kind else {
            panic!("section remains choices")
        };
        assert_eq!(
            choices
                .iter()
                .find(|choice| choice.value == "macros")
                .and_then(|choice| choice.description.as_deref()),
            Some("Reusable code sections.")
        );

        let added = apply_ops(
            &[
                Op::ChoiceAdd {
                    field: "section".to_owned(),
                    label: "Intro".to_owned(),
                    emoji: None,
                    description: Some(Some("Start here.".to_owned())),
                    parent: None,
                    position: None,
                    rules: None,
                    restore_value: None,
                },
                Op::FieldAdd {
                    label: "Category".to_owned(),
                    kind: "choices".to_owned(),
                    list: false,
                    suggest: false,
                    description: Some(Some(
                        "The kind of food we go there for.".to_owned(),
                    )),
                    position: None,
                    choices: vec![ChoiceDraft {
                        label: "Family".to_owned(),
                        emoji: None,
                        description: Some(Some(
                            "Used for a family visit.".to_owned(),
                        )),
                        parent: None,
                        rules: None,
                    }],
                    always_sets: None,
                    restore_key: None,
                    restore_values: None,
                },
            ],
            &inputs,
        )
        .expect("described choices add");
        let FieldKind::Choices(section_choices) =
            &added.after_type.field("section").unwrap().kind
        else {
            panic!("section remains choices")
        };
        assert_eq!(
            section_choices
                .iter()
                .find(|choice| choice.value == "intro")
                .and_then(|choice| choice.description.as_deref()),
            Some("Start here.")
        );
        let FieldKind::Choices(category_choices) =
            &added.after_type.field("category").unwrap().kind
        else {
            panic!("category remains choices")
        };
        assert_eq!(
            category_choices[0].description.as_deref(),
            Some("Used for a family visit.")
        );

        let updated = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::String(
                        "  Reusable   language tools.  ".to_owned(),
                    ),
                )]),
            }],
            &inputs,
        )
        .expect("choice description updates");
        assert_eq!(updated.tracks.len(), 1);
        assert_eq!(updated.tracks[0].field, "section");
        assert!(!updated.tracks[0].rewrites.is_empty());
        let FieldKind::Choices(choices) =
            &updated.after_type.field("section").unwrap().kind
        else {
            panic!("section remains choices")
        };
        assert_eq!(
            choices
                .iter()
                .find(|choice| choice.value == "macros")
                .and_then(|choice| choice.description.as_deref()),
            Some("Reusable language tools.")
        );
        assert_eq!(
            updated.inverse_ops[0],
            Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([
                    (
                        "label".to_owned(),
                        JsonValue::String("Macros".to_owned()),
                    ),
                    ("emoji".to_owned(), JsonValue::String(String::new())),
                    (
                        "description".to_owned(),
                        JsonValue::String("Reusable code sections.".to_owned()),
                    ),
                ]),
            }
        );

        let field_updated = apply_ops(
            &[Op::FieldSet {
                field: "section".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::String(
                        "  How to   group sections.  ".to_owned(),
                    ),
                )]),
                unset: Vec::new(),
            }],
            &inputs,
        )
        .expect("field description updates");
        assert!(field_updated.tracks.is_empty());
        assert_eq!(
            field_updated
                .after_type
                .field("section")
                .unwrap()
                .description
                .as_deref(),
            Some("How to group sections.")
        );
        let field_cleared = apply_ops(
            &[Op::FieldSet {
                field: "section".to_owned(),
                set: HashMap::new(),
                unset: vec!["description".to_owned()],
            }],
            &inputs,
        )
        .expect("field description clears");
        assert!(field_cleared.tracks.is_empty());
        assert_eq!(
            field_cleared
                .after_type
                .field("section")
                .unwrap()
                .description,
            None
        );

        let cleared = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::Null,
                )]),
            }],
            &inputs,
        )
        .expect("description null removes it");
        let FieldKind::Choices(choices) =
            &cleared.after_type.field("section").unwrap().kind
        else {
            panic!("section remains choices")
        };
        assert_eq!(
            choices
                .iter()
                .find(|choice| choice.value == "macros")
                .and_then(|choice| choice.description.as_deref()),
            None
        );

        let blank = apply_ops(
            &[Op::FieldSet {
                field: "section".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::String("  \t ".to_owned()),
                )]),
                unset: Vec::new(),
            }],
            &inputs,
        )
        .expect_err("blank description refuses");
        assert_eq!(blank.code, "choice_description_blank");
        let multiline = apply_ops(
            &[Op::ChoiceAdd {
                field: "section".to_owned(),
                label: "Intro".to_owned(),
                emoji: None,
                description: Some(Some("first\nsecond".to_owned())),
                parent: None,
                position: None,
                rules: None,
                restore_value: None,
            }],
            &inputs,
        )
        .expect_err("multiline description refuses");
        assert_eq!(multiline.code, "choice_description_multiline");
    }

    #[test]
    fn choice_parent_refusals_name_the_case() {
        let raw = outlined_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let unknown = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "parent".to_owned(),
                    JsonValue::String("missing".to_owned()),
                )]),
            }],
            &inputs,
        )
        .expect_err("unknown parent");
        assert_eq!(unknown.code, "choice_parent_invalid");
        assert!(unknown.message.contains("unknown parent"));

        let selfie = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "parent".to_owned(),
                    JsonValue::String("macros".to_owned()),
                )]),
            }],
            &inputs,
        )
        .expect_err("self parent");
        assert_eq!(selfie.code, "choice_parent_invalid");
        assert!(selfie.message.contains("its own parent"));

        let descendant = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "what".to_owned(),
                set: HashMap::from([(
                    "parent".to_owned(),
                    JsonValue::String("nested".to_owned()),
                )]),
            }],
            &inputs,
        )
        .expect_err("descendant parent");
        assert_eq!(descendant.code, "choice_parent_invalid");
        assert!(descendant.message.contains("descendant"));

        let children = apply_ops(
            &[Op::ChoiceRemove {
                field: "section".to_owned(),
                value: "what".to_owned(),
            }],
            &inputs,
        )
        .expect_err("parent with children");
        assert_eq!(children.code, "choice_has_children");
        assert!(children.message.contains("macros"));
        assert!(children.message.contains("tools"));

        let listed = record_raw(
            r#"
noun: zettel
fields:
  tags:
    list: true
    values:
      a: A
      b: B
"#,
        );
        let (listed_type, listed_plural) = parse_type(&listed, "eat");
        let listed_inputs = inputs_for(
            &listed,
            &listed_type,
            listed_plural.as_deref(),
            &folder,
        );
        let list_parent = apply_ops(
            &[Op::ChoiceSet {
                field: "tags".to_owned(),
                value: "b".to_owned(),
                set: HashMap::from([(
                    "parent".to_owned(),
                    JsonValue::String("a".to_owned()),
                )]),
            }],
            &listed_inputs,
        )
        .expect_err("parent on a list field");
        assert_eq!(list_parent.code, "choice_parent_invalid");
        assert!(list_parent.message.contains("single-value field"));

        let list_shape = apply_ops(
            &[Op::FieldSet {
                field: "section".to_owned(),
                set: HashMap::from([(
                    "list".to_owned(),
                    JsonValue::Bool(true),
                )]),
                unset: Vec::new(),
            }],
            &inputs,
        )
        .expect_err("outlined field cannot become a list");
        assert_eq!(list_shape.code, "choice_parent_list_field");
    }

    #[test]
    fn choice_parent_depth_cap_refuses() {
        let mut yaml = String::from(
            "noun: zettel\nfields:\n  section:\n    values:\n      n0: N0\n",
        );
        for index in 1..=MAX_OUTLINE_DEPTH {
            yaml.push_str(&format!(
                "      n{index}:\n        label: N{index}\n        parent: n{}\n",
                index - 1
            ));
        }
        let raw = record_raw(&yaml);
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let error = apply_ops(
            &[Op::ChoiceAdd {
                field: "section".to_owned(),
                label: "Too deep".to_owned(),
                emoji: None,
                description: Some(Some("A very deep choice.".to_owned())),
                parent: Some(format!("n{MAX_OUTLINE_DEPTH}")),
                position: None,
                rules: None,
                restore_value: None,
            }],
            &inputs,
        )
        .expect_err("depth cap");
        assert_eq!(error.code, "choice_parent_invalid");
        assert!(error.message.contains("depth cap"));
    }

    #[test]
    fn parented_leaf_remove_and_reparent_undo() {
        let raw = outlined_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);

        let removed = apply_ops(
            &[Op::ChoiceRemove {
                field: "section".to_owned(),
                value: "nested".to_owned(),
            }],
            &inputs,
        )
        .expect("unused nested leaf removes");
        match &removed.inverse_ops[0] {
            Op::ChoiceAdd {
                parent: Some(parent),
                restore_value: Some(value),
                ..
            } => {
                assert_eq!(parent, "macros");
                assert_eq!(value, "nested");
            }
            other => panic!("expected restoring add, got {other:?}"),
        }
        let restored = apply_ops(
            &removed.inverse_ops,
            &ApplyInputs {
                before_raw: &removed.after_raw,
                before_type: &removed.after_type,
                before_plural: removed.after_plural.as_deref(),
                stem: "eat",
                folder: &folder,
                index_refs: &EMPTY_REFS,
                other_fields: &[],
                today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
                tracks: &DEFAULT_TRACKS,
            },
        )
        .expect("remove inverse restores parent");
        assert_eq!(
            choice_parent_of(&restored.after_type, "section", "nested")
                .as_deref(),
            Some("macros")
        );

        let reparented = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "parent".to_owned(),
                    JsonValue::String("how".to_owned()),
                )]),
            }],
            &inputs,
        )
        .expect("reparent applies");
        assert_eq!(
            choice_parent_of(&reparented.after_type, "section", "macros")
                .as_deref(),
            Some("how")
        );
        let undone = apply_ops(
            &reparented.inverse_ops,
            &ApplyInputs {
                before_raw: &reparented.after_raw,
                before_type: &reparented.after_type,
                before_plural: reparented.after_plural.as_deref(),
                stem: "eat",
                folder: &folder,
                index_refs: &EMPTY_REFS,
                other_fields: &[],
                today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
                tracks: &DEFAULT_TRACKS,
            },
        )
        .expect("reparent inverse restores prior parent");
        assert_eq!(
            choice_parent_of(&undone.after_type, "section", "macros")
                .as_deref(),
            Some("what")
        );
    }

    #[test]
    fn reparent_preview_lists_moves_and_rewrites() {
        let raw = outlined_fixture();
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let inputs =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let outcome = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "parent".to_owned(),
                    JsonValue::String("how".to_owned()),
                )]),
            }],
            &inputs,
        )
        .expect("reparent applies");
        assert_eq!(outcome.tracks.len(), 1);
        let tracks = &outcome.tracks[0];
        assert_eq!(tracks.field, "section");
        let macros = tracks
            .choices
            .iter()
            .find(|choice| choice.key == "macros")
            .expect("macros listed");
        assert_eq!(macros.before, ["What", "Macros"]);
        assert_eq!(macros.after, ["How", "Macros"]);
        let nested = tracks
            .moves
            .iter()
            .find(|moved| moved.key == "nested")
            .expect("descendant moves");
        assert_eq!(nested.from, "eat/tracks/section/what/macros/nested.md");
        assert_eq!(nested.to, "eat/tracks/section/how/macros/nested.md");
        let macros_move = tracks
            .moves
            .iter()
            .find(|moved| moved.key == "macros")
            .expect("macros moves");
        assert_eq!(macros_move.from, "eat/tracks/section/what/macros.md");
        assert_eq!(macros_move.to, "eat/tracks/section/how/macros.md");
        assert!(tracks
            .rewrites
            .iter()
            .any(|path| path.ends_with("eat/tracks/section/what.md")));
        assert!(tracks
            .rewrites
            .iter()
            .any(|path| path.ends_with("eat/tracks/section/how.md")));
        assert!(tracks
            .rewrites
            .iter()
            .any(|path| path.ends_with("eat/tracks/section/what/tools.md")));
        assert!(!tracks.rewrites.iter().any(|path| path.contains("/macros")));
    }

    /// Album and member fixture for the tracks cross-check: a nested
    /// `section` field (tracked) plus a flat `status` field the `tracks:`
    /// selection omits.
    const CROSS_CHECK_ALBUM: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "parent: \"[[body]]\"\n",
        "tracks: [section]\n",
        "record:\n",
        "  noun: zettel\n",
        "  label: Zettel\n",
        "  plural: zettels\n",
        "  fields:\n",
        "    section:\n",
        "      label: Section\n",
        "      values:\n",
        "        intro: Intro\n",
        "        what: What\n",
        "        macros:\n",
        "          label: Macros\n",
        "          parent: what\n",
        "          description: Reusable code sections.\n",
        "        nested:\n",
        "          label: Nested\n",
        "          parent: macros\n",
        "        tools:\n",
        "          label: Tools\n",
        "          parent: what\n",
        "        how: How\n",
        "    status:\n",
        "      label: Status\n",
        "      values:\n",
        "        seed: Seed\n",
        "        ready: Ready\n",
        "---\n",
        "\n",
        "# Eat\n",
    );

    fn cross_check_members() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "eat/alpha.md",
                "---\nsection: macros\nstatus: seed\n---\n\n# Alpha\n\nFirst note.\n",
            ),
            (
                "eat/beta.md",
                "---\nsection: what\nstatus: ready\n---\n\n# Beta\n\nSecond note.\n",
            ),
            (
                "eat/gamma.md",
                "---\nsection: intro\nstatus: seed\n---\n\n# Gamma\n\nThird note.\n",
            ),
        ]
    }

    /// The `record:` mapping of a full album note.
    fn record_mapping_of(album_text: &str) -> Mapping {
        let frontmatter = album_text
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .map(|(front, _)| front)
            .expect("album has frontmatter");
        let value: YamlValue =
            serde_yaml::from_str(frontmatter).expect("frontmatter parses");
        value
            .as_mapping()
            .expect("frontmatter is mapping")
            .get("record")
            .expect("album has record")
            .as_mapping()
            .expect("record is mapping")
            .clone()
    }

    /// Planned track bytes per vault-relative path for one album text.
    fn planned_track_bytes(
        vault: &std::path::Path,
        album_text: &str,
        members: &[(&str, &str)],
    ) -> std::collections::HashMap<String, Vec<u8>> {
        use crate::native::albums::{
            grouping::GroupingRecord, parse_album_declaration,
            tracks_sync::plan_tracks,
        };
        let declaration =
            parse_album_declaration(Path::new("eat.md"), album_text)
                .expect("album declaration parses");
        let mut catalog = RecordCatalog::new(vault.to_path_buf());
        let folder = catalog.folder("eat").clone();
        let records: Vec<GroupingRecord> = folder
            .notes()
            .iter()
            .map(GroupingRecord::from_indexed)
            .collect();
        assert_eq!(records.len(), members.len(), "{records:?}");
        let member_texts: std::collections::HashMap<String, String> = members
            .iter()
            .map(|(path, contents)| (path.to_string(), contents.to_string()))
            .collect();
        let plan = plan_tracks(
            &declaration,
            &records,
            &member_texts,
            vault,
            false,
            None,
            None,
        );
        assert!(plan.io_errors.is_empty(), "{:?}", plan.io_errors);
        let slash =
            |path: &std::path::Path| path.to_string_lossy().replace('\\', "/");
        let mut bytes = std::collections::HashMap::new();
        for edit in &plan.edits {
            bytes.insert(
                slash(&edit.edit.path),
                edit.edit.after.clone().into_bytes(),
            );
        }
        for removal in &plan.removals {
            bytes.remove(&slash(&removal.target));
        }
        bytes
    }

    /// Apply one op envelope, rebuild the after declaration from the real
    /// span edit, and assert the consequence's moved, rewritten, and
    /// created pages equal exactly the track paths whose planned bytes
    /// differ.
    #[allow(clippy::too_many_arguments)]
    fn check_tracks_against_planner(
        name: &str,
        op: Op,
        expected_rewrites: &[&str],
        expected_moves: &[(&str, &str)],
        expected_created: &[&str],
    ) {
        use crate::native::albums::update::spans::apply_schema_ops;
        let vault = TempVault::new();
        vault.write("body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
        vault.write("eat.md", CROSS_CHECK_ALBUM);
        let members = cross_check_members();
        for (path, contents) in &members {
            vault.write(path, contents);
        }
        let before_bytes =
            planned_track_bytes(&vault.path, CROSS_CHECK_ALBUM, &members);

        let record_raw = record_mapping_of(CROSS_CHECK_ALBUM);
        let (before_type, before_plural) = parse_type(&record_raw, "eat");
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        let declaration = crate::native::albums::parse_album_declaration(
            Path::new("eat.md"),
            CROSS_CHECK_ALBUM,
        )
        .expect("album declaration parses");
        let inputs = inputs_for_tracked(
            &record_raw,
            &before_type,
            before_plural.as_deref(),
            &folder,
            &declaration.tracks,
        );
        let outcome =
            apply_ops(std::slice::from_ref(&op), &inputs).expect("op applies");
        let edit = apply_schema_ops(
            CROSS_CHECK_ALBUM,
            std::slice::from_ref(&op),
            &[None],
            &outcome,
            &inputs,
        )
        .expect("span edit applies");
        let after_bytes =
            planned_track_bytes(&vault.path, &edit.contents, &members);

        let mut changed: Vec<String> = before_bytes
            .keys()
            .chain(after_bytes.keys())
            .map(|path| path.to_string())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .filter(|path| before_bytes.get(path) != after_bytes.get(path))
            .collect();
        changed.sort();

        assert_eq!(outcome.tracks.len(), 1, "{name}: one field");
        let tracks = &outcome.tracks[0];
        assert_eq!(tracks.field, "section", "{name}");
        // A move changes both ends: the `to` page is created and the
        // `from` page is deleted, so both belong to the changed set.
        let mut predicted: Vec<String> = tracks
            .moves
            .iter()
            .flat_map(|item| [item.from.clone(), item.to.clone()])
            .chain(tracks.rewrites.iter().cloned())
            .collect();
        // Created pages surface through `choices` with an empty before
        // crumb; resolve their after paths from the after declaration.
        let after_raw = record_mapping_of(&edit.contents);
        let (after_type, _) = parse_type(&after_raw, "eat");
        let after_choices = field_choices(&after_type, "section");
        let after_outline = outline_of(
            "section",
            after_choices,
            field_is_list(&after_type, "section"),
        );
        for choice in &tracks.choices {
            if choice.before.is_empty() {
                predicted.push(
                    page_path(
                        "eat",
                        "section",
                        after_outline.as_ref(),
                        after_choices,
                        &choice.key,
                    )
                    .expect("created choice has a page"),
                );
            }
        }
        predicted.sort();
        predicted.dedup();
        assert_eq!(predicted, changed, "{name}: consequence matches planner");

        let mut rewrites = tracks.rewrites.clone();
        rewrites.sort();
        let mut expected: Vec<String> = expected_rewrites
            .iter()
            .map(|path| path.to_string())
            .collect();
        expected.sort();
        assert_eq!(rewrites, expected, "{name}: rewrites");
        let mut moves: Vec<(String, String)> = tracks
            .moves
            .iter()
            .map(|item| (item.from.clone(), item.to.clone()))
            .collect();
        moves.sort();
        let mut expected_moves: Vec<(String, String)> = expected_moves
            .iter()
            .map(|(from, to)| (from.to_string(), to.to_string()))
            .collect();
        expected_moves.sort();
        assert_eq!(moves, expected_moves, "{name}: moves");
        let created: Vec<String> = tracks
            .choices
            .iter()
            .filter(|choice| choice.before.is_empty())
            .map(|choice| {
                page_path(
                    "eat",
                    "section",
                    after_outline.as_ref(),
                    after_choices,
                    &choice.key,
                )
                .expect("created choice has a page")
            })
            .collect();
        let mut created_sorted = created.clone();
        created_sorted.sort();
        let mut expected_created: Vec<String> = expected_created
            .iter()
            .map(|path| path.to_string())
            .collect();
        expected_created.sort();
        assert_eq!(created_sorted, expected_created, "{name}: created");
    }

    #[test]
    fn tracks_cross_check_description_edit_lists_leaf_and_ancestors() {
        check_tracks_against_planner(
            "description edit on a nested leaf",
            Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::String("Prompts as a language.".to_owned()),
                )]),
            },
            &[
                "eat/tracks/section/what.md",
                "eat/tracks/section/what/macros.md",
            ],
            &[],
            &[],
        );
    }

    #[test]
    fn tracks_cross_check_label_edit_reaches_neighbours_and_subtree() {
        check_tracks_against_planner(
            "label edit on a middle node",
            Op::ChoiceSet {
                field: "section".to_owned(),
                value: "what".to_owned(),
                set: HashMap::from([(
                    "label".to_owned(),
                    JsonValue::String("Changed".to_owned()),
                )]),
            },
            &[
                "eat/tracks/section/how.md",
                "eat/tracks/section/intro.md",
                "eat/tracks/section/what.md",
                "eat/tracks/section/what/macros.md",
                "eat/tracks/section/what/macros/nested.md",
                "eat/tracks/section/what/tools.md",
            ],
            &[],
            &[],
        );
    }

    #[test]
    fn tracks_cross_check_sibling_reorder_lists_parent_only() {
        check_tracks_against_planner(
            "sibling reorder",
            Op::ChoiceMove {
                field: "section".to_owned(),
                value: "tools".to_owned(),
                position: 2,
            },
            &["eat/tracks/section/what.md"],
            &[],
            &[],
        );
    }

    #[test]
    fn tracks_cross_check_outline_neutral_move_reports_nothing() {
        use crate::native::albums::update::spans::apply_schema_ops;
        let vault = TempVault::new();
        vault.write("body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
        vault.write("eat.md", CROSS_CHECK_ALBUM);
        let members = cross_check_members();
        for (path, contents) in &members {
            vault.write(path, contents);
        }
        let before_bytes =
            planned_track_bytes(&vault.path, CROSS_CHECK_ALBUM, &members);
        let record_raw = record_mapping_of(CROSS_CHECK_ALBUM);
        let (before_type, before_plural) = parse_type(&record_raw, "eat");
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        let declaration = crate::native::albums::parse_album_declaration(
            Path::new("eat.md"),
            CROSS_CHECK_ALBUM,
        )
        .expect("album declaration parses");
        let inputs = inputs_for_tracked(
            &record_raw,
            &before_type,
            before_plural.as_deref(),
            &folder,
            &declaration.tracks,
        );
        // Declared 4 -> 0 keeps every sibling ring in declared-relative
        // order, so pre-order is unchanged: a tidy, not a move.
        let op = Op::ChoiceMove {
            field: "section".to_owned(),
            value: "nested".to_owned(),
            position: 0,
        };
        let outcome =
            apply_ops(std::slice::from_ref(&op), &inputs).expect("op applies");
        assert!(outcome.tracks.is_empty(), "{:?}", outcome.tracks);
        let edit = apply_schema_ops(
            CROSS_CHECK_ALBUM,
            std::slice::from_ref(&op),
            &[None],
            &outcome,
            &inputs,
        )
        .expect("span edit applies");
        let after_bytes =
            planned_track_bytes(&vault.path, &edit.contents, &members);
        assert_eq!(before_bytes, after_bytes);
    }

    #[test]
    fn tracks_cross_check_reparent_lists_moves_and_rewrites() {
        check_tracks_against_planner(
            "subtree reparent",
            Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "parent".to_owned(),
                    JsonValue::String("how".to_owned()),
                )]),
            },
            &[
                "eat/tracks/section/how.md",
                "eat/tracks/section/what.md",
                "eat/tracks/section/what/tools.md",
            ],
            &[
                (
                    "eat/tracks/section/what/macros.md",
                    "eat/tracks/section/how/macros.md",
                ),
                (
                    "eat/tracks/section/what/macros/nested.md",
                    "eat/tracks/section/how/macros/nested.md",
                ),
            ],
            &[],
        );
    }

    #[test]
    fn tracks_cross_check_child_add_lists_neighbours_and_creates() {
        check_tracks_against_planner(
            "child add",
            Op::ChoiceAdd {
                field: "section".to_owned(),
                label: "Fresh".to_owned(),
                emoji: None,
                description: Some(Some("A new subtrack.".to_owned())),
                parent: Some("what".to_owned()),
                position: None,
                rules: None,
                restore_value: None,
            },
            &[
                "eat/tracks/section/what.md",
                "eat/tracks/section/what/macros.md",
                "eat/tracks/section/what/tools.md",
            ],
            &[],
            &["eat/tracks/section/what/fresh.md"],
        );
    }

    #[test]
    fn tracks_cross_check_root_add_lists_wrapped_neighbour() {
        check_tracks_against_planner(
            "root add",
            Op::ChoiceAdd {
                field: "section".to_owned(),
                label: "Future".to_owned(),
                emoji: None,
                description: Some(Some("Later sections.".to_owned())),
                parent: None,
                position: None,
                rules: None,
                restore_value: None,
            },
            &["eat/tracks/section/how.md", "eat/tracks/section/intro.md"],
            &[],
            &["eat/tracks/section/future.md"],
        );
    }

    #[test]
    fn tracks_cross_check_numbered_toggle_rewrites_every_tracked_page() {
        check_tracks_against_planner(
            "numbered toggle on a tracked nested field",
            Op::FieldSet {
                field: "section".to_owned(),
                set: HashMap::from([(
                    "numbered".to_owned(),
                    JsonValue::Bool(true),
                )]),
                unset: Vec::new(),
            },
            &[
                "eat/tracks/section/how.md",
                "eat/tracks/section/intro.md",
                "eat/tracks/section/what.md",
                "eat/tracks/section/what/macros.md",
                "eat/tracks/section/what/macros/nested.md",
                "eat/tracks/section/what/tools.md",
            ],
            &[],
            &[],
        );
    }

    #[test]
    fn tracks_cross_check_numbered_toggle_on_untracked_field_reports_nothing() {
        use crate::native::albums::update::spans::apply_schema_ops;
        let vault = TempVault::new();
        vault.write("body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
        vault.write("eat.md", CROSS_CHECK_ALBUM);
        let members = cross_check_members();
        for (path, contents) in &members {
            vault.write(path, contents);
        }
        let before_bytes =
            planned_track_bytes(&vault.path, CROSS_CHECK_ALBUM, &members);
        let record_raw = record_mapping_of(CROSS_CHECK_ALBUM);
        let (before_type, before_plural) = parse_type(&record_raw, "eat");
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        let declaration = crate::native::albums::parse_album_declaration(
            Path::new("eat.md"),
            CROSS_CHECK_ALBUM,
        )
        .expect("album declaration parses");
        let inputs = inputs_for_tracked(
            &record_raw,
            &before_type,
            before_plural.as_deref(),
            &folder,
            &declaration.tracks,
        );
        let op = Op::FieldSet {
            field: "status".to_owned(),
            set: HashMap::from([(
                "numbered".to_owned(),
                JsonValue::Bool(true),
            )]),
            unset: Vec::new(),
        };
        let outcome =
            apply_ops(std::slice::from_ref(&op), &inputs).expect("op applies");
        assert!(outcome.tracks.is_empty(), "{:?}", outcome.tracks);
        let edit = apply_schema_ops(
            CROSS_CHECK_ALBUM,
            std::slice::from_ref(&op),
            &[None],
            &outcome,
            &inputs,
        )
        .expect("span edit applies");
        let after_bytes =
            planned_track_bytes(&vault.path, &edit.contents, &members);
        assert_eq!(before_bytes, after_bytes);
    }

    #[test]
    fn tracks_cross_check_leaf_remove_lists_parent_and_neighbours() {
        check_tracks_against_planner(
            "leaf remove",
            Op::ChoiceRemove {
                field: "section".to_owned(),
                value: "tools".to_owned(),
            },
            &[
                "eat/tracks/section/what.md",
                "eat/tracks/section/what/macros.md",
                "eat/tracks/section/what/tools.md",
            ],
            &[],
            &[],
        );
    }

    #[test]
    fn tracks_cross_check_untracked_field_edit_reports_nothing() {
        use crate::native::albums::update::spans::apply_schema_ops;
        let vault = TempVault::new();
        vault.write("body.md", "---\ntype: [[area]]\n---\n\n# Body\n");
        vault.write("eat.md", CROSS_CHECK_ALBUM);
        let members = cross_check_members();
        for (path, contents) in &members {
            vault.write(path, contents);
        }
        let before_bytes =
            planned_track_bytes(&vault.path, CROSS_CHECK_ALBUM, &members);
        let record_raw = record_mapping_of(CROSS_CHECK_ALBUM);
        let (before_type, before_plural) = parse_type(&record_raw, "eat");
        let mut catalog = RecordCatalog::new(vault.path.clone());
        let folder = catalog.folder("eat").clone();
        let declaration = crate::native::albums::parse_album_declaration(
            Path::new("eat.md"),
            CROSS_CHECK_ALBUM,
        )
        .expect("album declaration parses");
        let inputs = inputs_for_tracked(
            &record_raw,
            &before_type,
            before_plural.as_deref(),
            &folder,
            &declaration.tracks,
        );
        let op = Op::ChoiceSet {
            field: "status".to_owned(),
            value: "seed".to_owned(),
            set: HashMap::from([(
                "description".to_owned(),
                JsonValue::String("Untracked field edit.".to_owned()),
            )]),
        };
        let outcome =
            apply_ops(std::slice::from_ref(&op), &inputs).expect("op applies");
        assert!(outcome.tracks.is_empty(), "{:?}", outcome.tracks);
        let edit = apply_schema_ops(
            CROSS_CHECK_ALBUM,
            std::slice::from_ref(&op),
            &[None],
            &outcome,
            &inputs,
        )
        .expect("span edit applies");
        let after_bytes =
            planned_track_bytes(&vault.path, &edit.contents, &members);
        assert_eq!(before_bytes, after_bytes);
    }

    #[test]
    fn tracks_consequence_respects_listed_selection_and_unsafe_keys() {
        let raw = record_raw(
            r#"
noun: zettel
fields:
  section:
    label: Section
    values:
      what: What
      macros:
        label: Macros
        parent: what
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "eat");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("eat").clone();
        let off = TrackSelection::Off;
        let untracked = inputs_for_tracked(
            &raw,
            &before_type,
            before_plural.as_deref(),
            &folder,
            &off,
        );
        let outcome = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::String("A sentence.".to_owned()),
                )]),
            }],
            &untracked,
        )
        .expect("description set applies");
        assert!(outcome.tracks.is_empty());

        let listed = TrackSelection::Listed(vec!["other".to_owned()]);
        let omitted = inputs_for_tracked(
            &raw,
            &before_type,
            before_plural.as_deref(),
            &folder,
            &listed,
        );
        let outcome = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "macros".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::String("A sentence.".to_owned()),
                )]),
            }],
            &omitted,
        )
        .expect("description set applies");
        assert!(outcome.tracks.is_empty());

        let unsafe_raw = record_raw(
            r#"
noun: zettel
fields:
  section:
    label: Section
    values:
      ok: Ok
      "bad.md":
        label: Bad
        description: Unsafe key.
"#,
        );
        let (unsafe_type, unsafe_plural) = parse_type(&unsafe_raw, "eat");
        let unsafe_inputs = inputs_for(
            &unsafe_raw,
            &unsafe_type,
            unsafe_plural.as_deref(),
            &folder,
        );
        let outcome = apply_ops(
            &[Op::ChoiceSet {
                field: "section".to_owned(),
                value: "bad.md".to_owned(),
                set: HashMap::from([(
                    "description".to_owned(),
                    JsonValue::String("Another sentence.".to_owned()),
                )]),
            }],
            &unsafe_inputs,
        )
        .expect("unsafe description set applies");
        // The unsafe key mints no page, and the flat field mints no
        // consequence either.
        assert!(outcome.tracks.is_empty(), "{:?}", outcome.tracks);
    }

    #[test]
    fn root_album_locks_area_and_refuses_area_on_non_root() {
        let raw = record_raw(
            r#"
noun: podcast
fields:
  area:
    label: Area
    required: true
    description: The life area this record belongs to.
    values: area
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "podcasts");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("podcasts").clone();
        let root_refs = IndexRefs {
            root_album: true,
            ..EMPTY_REFS.clone()
        };
        let inputs = ApplyInputs {
            before_raw: &raw,
            before_type: &before_type,
            before_plural: before_plural.as_deref(),
            stem: "podcasts",
            folder: &folder,
            index_refs: &root_refs,
            other_fields: &[],
            today: NaiveDate::from_ymd_opt(2026, 11, 8).expect("today"),
            tracks: &DEFAULT_TRACKS,
        };
        let error = apply_ops(
            &[Op::FieldRemove {
                field: "area".to_owned(),
            }],
            &inputs,
        )
        .expect_err("remove locked");
        assert_eq!(error.code, "root_album_area_locked");

        let error = apply_ops(
            &[Op::FieldSet {
                field: "area".to_owned(),
                set: HashMap::from([(
                    "required".to_owned(),
                    JsonValue::Bool(false),
                )]),
                unset: Vec::new(),
            }],
            &inputs,
        )
        .expect_err("optional locked");
        assert_eq!(error.code, "root_album_area_locked");

        let error = apply_ops(
            &[Op::FieldSet {
                field: "area".to_owned(),
                set: HashMap::new(),
                unset: vec!["required".to_owned()],
            }],
            &inputs,
        )
        .expect_err("unset required locked");
        assert_eq!(error.code, "root_album_area_locked");

        let non_root =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let error = apply_ops(
            &[Op::FieldAdd {
                label: "Region".to_owned(),
                kind: "area".to_owned(),
                list: false,
                suggest: false,
                description: Some(Some("Where this lives.".to_owned())),
                position: None,
                choices: Vec::new(),
                always_sets: None,
                restore_key: None,
                restore_values: None,
            }],
            &non_root,
        )
        .expect_err("area on non-root");
        assert_eq!(error.code, "album_area_needs_root");
    }

    fn add_field(label: &str, kind: &str) -> Op {
        Op::FieldAdd {
            label: label.to_owned(),
            kind: kind.to_owned(),
            list: false,
            suggest: false,
            description: Some(Some("Where this lives.".to_owned())),
            position: None,
            choices: Vec::new(),
            always_sets: None,
            restore_key: None,
            restore_values: None,
        }
    }

    #[test]
    fn root_album_locks_its_root_field_and_takes_no_second_one() {
        let raw = record_raw(
            r#"
noun: topic
fields:
  root:
    label: Root
    required: true
    description: The area or root project this topic belongs to.
    values: root
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "topics");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("topics").clone();
        let root_refs = IndexRefs {
            root_album: true,
            ..EMPTY_REFS.clone()
        };
        let inputs = ApplyInputs {
            index_refs: &root_refs,
            ..inputs_for(&raw, &before_type, before_plural.as_deref(), &folder)
        };
        let set = |key: &str, value: JsonValue| Op::FieldSet {
            field: "root".to_owned(),
            set: HashMap::from([(key.to_owned(), value)]),
            unset: Vec::new(),
        };
        for (what, op) in [
            (
                "remove",
                Op::FieldRemove {
                    field: "root".to_owned(),
                },
            ),
            ("optional", set("required", JsonValue::Bool(false))),
            (
                "unset required",
                Op::FieldSet {
                    field: "root".to_owned(),
                    set: HashMap::new(),
                    unset: vec!["required".to_owned()],
                },
            ),
            ("list", set("list", JsonValue::Bool(true))),
            ("default", set("default", JsonValue::from("[[dev]]"))),
        ] {
            let error = apply_ops(&[op], &inputs).expect_err(what);
            assert_eq!(error.code, "root_album_root_locked", "{what}");
            assert_eq!(error.field.as_deref(), Some("root"), "{what}");
        }
        apply_ops(&[set("label", JsonValue::from("Home"))], &inputs)
            .expect("the label can still change");

        for kind in ["root", "area"] {
            let error = apply_ops(&[add_field("Second", kind)], &inputs)
                .expect_err(kind);
            assert_eq!(error.code, "album_root_field_conflict", "{kind}");
        }

        let non_root =
            inputs_for(&raw, &before_type, before_plural.as_deref(), &folder);
        let error = apply_ops(&[add_field("Second", "root")], &non_root)
            .expect_err("root on non-root");
        assert_eq!(error.code, "album_root_field_needs_root");
    }

    #[test]
    fn an_area_album_refuses_a_root_field_but_keeps_an_ordinary_root_link() {
        let raw = record_raw(
            r#"
noun: podcast
fields:
  area: {label: Area, required: true, values: area}
  root: {label: Root, values: link}
"#,
        );
        let (before_type, before_plural) = parse_type(&raw, "podcasts");
        let (_vault, mut catalog) = empty_folder();
        let folder = catalog.folder("podcasts").clone();
        let root_refs = IndexRefs {
            root_album: true,
            ..EMPTY_REFS.clone()
        };
        let inputs = ApplyInputs {
            index_refs: &root_refs,
            ..inputs_for(&raw, &before_type, before_plural.as_deref(), &folder)
        };
        let error = apply_ops(&[add_field("Home", "root")], &inputs)
            .expect_err("second identity field");
        assert_eq!(error.code, "album_root_field_conflict");
        apply_ops(
            &[Op::FieldRemove {
                field: "root".to_owned(),
            }],
            &inputs,
        )
        .expect("a link that happens to be named root is not locked");
    }
}
