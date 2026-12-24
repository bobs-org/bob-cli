//! Record Note engine: schema, per-folder catalog, renderer, and planner.
//!
//! Shared Record Note schema, catalog, planner, renderer, and public CLI.
#![allow(dead_code)]

pub(crate) mod area;
pub(crate) mod catalog;
pub(crate) mod check;
pub(crate) mod choice_outline;
pub(crate) mod cli;
pub(crate) mod context;
pub(crate) mod fingerprint;
pub(crate) mod init;
pub(crate) mod notes_section;
pub(crate) mod plan;
pub(crate) mod prose_gate;
pub(crate) mod protocol;
pub(crate) mod render;
pub(crate) mod root;
pub(crate) mod rules;
pub(crate) mod schema;
pub(crate) mod show;
pub(crate) mod stage;
pub(crate) mod stem;
pub(crate) mod tidy;
mod update_batch;

#[allow(unused_imports)]
pub(crate) use catalog::{
    staged_record, FolderIndex, IndexedField, IndexedFieldValue, IndexedRecord,
    NearValueHint, RecordCatalog, StemLookup, ValueSuggestion,
};
#[allow(unused_imports)]
pub(crate) use choice_outline::{
    ChoiceOutline, OutlineNode, OutlineProblem, MAX_OUTLINE_DEPTH,
};
#[allow(unused_imports)]
pub(crate) use fingerprint::{
    parse_frontmatter_mapping, record_fingerprint, strip_bom,
};
#[allow(unused_imports)]
pub(crate) use plan::{
    display_scalar, display_value, plan_create, plan_create_with_identity,
    plan_fields, plan_fields_with_vault, plan_update, plan_update_with_vault,
    resolve_update_target, yaml_to_inputs, PlanUpdateRequest,
    PlannedRecordProperty, PlannedUpdateProperty, RecordCreatePlan,
    RecordCreateRequest, RecordFieldPlan, RecordPlanError, RecordPlanErrorCode,
    RecordPropertySource, RecordPropertyState, RecordStemSource,
    RecordUpdatePlan, RecordUpdateTargetError, RecordUpdateTargetErrorCode,
    ResolvedUpdateTarget,
};
#[allow(unused_imports)]
pub(crate) use render::{
    notes_take_signature, yaml_quote, yaml_string_scalar, AppliedRecordUpdate,
    RecordNoteInput, RecordRenderIdentity, RecordRenderRequest,
    RecordUpdateError, RecordUpdateErrorCode, RecordUpdateRequest,
    RenderedRecord,
};
#[allow(unused_imports)]
pub(crate) use rules::RecordRuleOrigin;
#[allow(unused_imports)]
pub(crate) use schema::{
    choice_label_from_yaml, choice_parent_is_invalid_sentinel,
    effective_choice_parent, invalid_parent_kind, invalid_parent_sentinel,
    record_value_json, ChoiceRules, FieldInputState, FieldKind, RecordChoice,
    RecordDate, RecordDiagnostic, RecordDiagnosticCode, RecordField,
    RecordFieldInput, RecordScalar, RecordType, RecordValue, RecordsConfig,
    ValidatedFieldInput, IDENTITY_FIELD_NAMES, INVALID_PARENT_SENTINEL,
};
