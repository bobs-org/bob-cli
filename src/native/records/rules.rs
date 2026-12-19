//! Pure, order-independent evaluator for `record.fields` choice-field rules.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
};

use chrono::NaiveDate;

use super::{
    plan::RecordPropertySource,
    schema::{
        FieldInputState, FieldKind, RecordChoice, RecordDate, RecordDiagnostic,
        RecordDiagnosticCode, RecordField, RecordFieldInput, RecordScalar,
        RecordType, RecordValue,
    },
};

/// Identifies the controlling choice whose rule governs a target field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordRuleOrigin {
    pub(crate) field: String,
    pub(crate) field_label: String,
    pub(crate) choice: String,
    pub(crate) choice_label: String,
}

impl RecordRuleOrigin {
    fn from_field_choice(field: &RecordField, choice: &RecordChoice) -> Self {
        Self {
            field: field.key.clone(),
            field_label: field.label.clone(),
            choice: choice.value.clone(),
            choice_label: choice.label.clone(),
        }
    }

    pub(crate) fn display_pair(&self) -> String {
        format!("{}={}", self.field, self.choice)
    }
}

/// Caller input classification for a single field before rule resolution.
#[derive(Debug, Clone)]
pub(crate) enum RuleFieldInput {
    Absent,
    SuppliedEmpty {
        ranges: Option<Vec<Range<usize>>>,
    },
    Valid {
        value: RecordValue,
        ranges: Option<Vec<Range<usize>>>,
    },
    Invalid,
}

/// Resolved create/hypothetical evaluation across all fields of a `RecordType`.
#[derive(Debug, Clone)]
pub(crate) struct CreateRuleEval {
    pub(crate) values: BTreeMap<String, RecordValue>,
    pub(crate) sources: BTreeMap<String, RecordPropertySource>,
    pub(crate) rule_by: BTreeMap<String, RecordRuleOrigin>,
    pub(crate) required_fields: BTreeSet<String>,
    pub(crate) missing: Vec<String>,
    pub(crate) invalid: Vec<RecordDiagnostic>,
    pub(crate) invalid_keys: BTreeSet<String>,
}

/// Resolved update evaluation across all fields of a `RecordType`.
#[derive(Debug, Clone)]
pub(crate) struct UpdateRuleEval {
    /// Post-update resolved values (explicit edits + cascaded fills + untouched currents).
    pub(crate) post_values: BTreeMap<String, RecordValue>,
    /// Auto-cascaded `(field_key, value)` pairs triggered by a changing choice.
    pub(crate) cascaded: BTreeMap<String, RecordValue>,
    /// Targets effectively required by active `require` rules or schema `required`.
    pub(crate) required_fields: BTreeSet<String>,
    /// Governing rule origin per field (`set` controller takes precedence over `require`).
    pub(crate) rule_by: BTreeMap<String, RecordRuleOrigin>,
    /// Fields locked by an active unchanged `set` rule (`set` origin still governing).
    pub(crate) locked_fields: BTreeSet<String>,
    /// Conditional missing targets newly triggered or explicitly cleared by this update.
    pub(crate) missing_targets: Vec<String>,
    /// Keys explicitly cleared (`SuppliedEmpty`) in caller inputs that became `missing_targets`.
    pub(crate) cleared_missing: BTreeSet<String>,
    /// Keys whose existing `SuppliedEmpty` removal became invalid or newly required.
    pub(crate) invalid: Vec<RecordDiagnostic>,
    pub(crate) invalid_keys: BTreeSet<String>,
    /// Non-fatal warnings for pre-existing drift left untouched by unrelated edits.
    pub(crate) warnings: Vec<RecordDiagnostic>,
}

/// Return field indices ordered so every controlling choice field (`always_sets`,
/// `rules.set`, and `rules.require`) appears ahead of every field it targets,
/// breaking ties (and any `require`-only cycles) by declared field order.
pub(crate) fn ordered_rule_field_indices(fields: &[RecordField]) -> Vec<usize> {
    let n = fields.len();
    let index_by_key: HashMap<&str, usize> = fields
        .iter()
        .enumerate()
        .map(|(idx, field)| (field.key.as_str(), idx))
        .collect();
    let (set_adj, set_in_degree) = build_set_graph(fields, &index_by_key);

    // Also prefer fields with `require` edges ahead of their required targets
    // whenever doing so does not introduce a cycle into the `set` DAG.
    let mut all_adj = set_adj.clone();
    let mut all_in_degree = set_in_degree;
    for (u, field) in fields.iter().enumerate() {
        let FieldKind::Choices(choices) = &field.kind else {
            continue;
        };
        let mut req_targets = BTreeSet::new();
        for choice in choices {
            for target in &choice.rules.require {
                if let Some(&v) = index_by_key.get(target.as_str())
                    && v != u
                    && !set_adj[u].contains(&v)
                {
                    req_targets.insert(v);
                }
            }
        }
        for v in req_targets {
            if !reachable(&all_adj, v, u) {
                all_adj[u].push(v);
                all_in_degree[v] += 1;
            }
        }
    }

    kahn_order(n, &all_adj, &mut all_in_degree)
}

/// Topological order strictly over `rules.set` / `always_sets` edges (which schema
/// validation guarantees is acyclic), preserving declared order on ties.
fn set_topo_order(fields: &[RecordField]) -> Vec<usize> {
    let index_by_key: HashMap<&str, usize> = fields
        .iter()
        .enumerate()
        .map(|(idx, field)| (field.key.as_str(), idx))
        .collect();
    let (adj, mut in_degree) = build_set_graph(fields, &index_by_key);
    kahn_order(fields.len(), &adj, &mut in_degree)
}

fn build_set_graph(
    fields: &[RecordField],
    index_by_key: &HashMap<&str, usize>,
) -> (Vec<Vec<usize>>, Vec<usize>) {
    let n = fields.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut in_degree: Vec<usize> = vec![0; n];
    for (u, field) in fields.iter().enumerate() {
        let mut targets = BTreeSet::new();
        for target in &field.always_sets {
            if let Some(&v) = index_by_key.get(target.as_str())
                && v != u
            {
                targets.insert(v);
            }
        }
        if let FieldKind::Choices(choices) = &field.kind {
            for choice in choices {
                for target in choice.rules.set.keys() {
                    if let Some(&v) = index_by_key.get(target.as_str())
                        && v != u
                    {
                        targets.insert(v);
                    }
                }
            }
        }
        for v in targets {
            adj[u].push(v);
            in_degree[v] += 1;
        }
    }
    (adj, in_degree)
}

fn kahn_order(
    n: usize,
    adj: &[Vec<usize>],
    in_degree: &mut [usize],
) -> Vec<usize> {
    let mut ready: BTreeSet<usize> =
        (0..n).filter(|&idx| in_degree[idx] == 0).collect();
    let mut order = Vec::with_capacity(n);
    while let Some(u) = ready.pop_first() {
        order.push(u);
        for &v in &adj[u] {
            in_degree[v] -= 1;
            if in_degree[v] == 0 {
                ready.insert(v);
            }
        }
    }
    if order.len() < n {
        // Defensive fallback (should be unreachable for validated DAGs).
        for idx in 0..n {
            if !order.contains(&idx) {
                order.push(idx);
            }
        }
    }
    order
}

fn reachable(adj: &[Vec<usize>], start: usize, goal: usize) -> bool {
    let mut stack = vec![start];
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if node == goal {
            return true;
        }
        if seen.insert(node) {
            stack.extend(adj[node].iter().copied());
        }
    }
    false
}

/// Evaluate create-time rules over validated caller inputs, `default:` values,
/// `rules.set` cascades/contradictions, and `rules.require` obligations.
pub(crate) fn evaluate_create_rules(
    record_type: &RecordType,
    inputs: &HashMap<String, RuleFieldInput>,
    today: NaiveDate,
) -> CreateRuleEval {
    let fields = &record_type.fields;
    let order = set_topo_order(fields);

    let mut values: BTreeMap<String, RecordValue> = BTreeMap::new();
    let mut sources: BTreeMap<String, RecordPropertySource> = BTreeMap::new();
    let mut rule_by: BTreeMap<String, RecordRuleOrigin> = BTreeMap::new();
    let mut active_sets: BTreeMap<String, (RecordValue, RecordRuleOrigin)> =
        BTreeMap::new();
    let mut invalid = Vec::new();
    let mut invalid_keys = BTreeSet::new();

    for idx in order {
        let field = &fields[idx];
        let input = inputs.get(&field.key).unwrap_or(&RuleFieldInput::Absent);
        let active_set = active_sets.get(&field.key).cloned();

        let resolved = match input {
            RuleFieldInput::Invalid => {
                invalid_keys.insert(field.key.clone());
                None
            }
            RuleFieldInput::SuppliedEmpty { ranges } => {
                if let Some((expected, origin)) = &active_set {
                    let msg = format!(
                        "choice rule {} sets `{}` to `{}`; field cannot be empty",
                        origin.display_pair(),
                        field.key,
                        format_value(field, expected, today),
                    );
                    invalid.push(rule_diagnostic(
                        record_type,
                        field,
                        RecordDiagnosticCode::RuleMismatch,
                        msg,
                        ranges.clone(),
                    ));
                    invalid_keys.insert(field.key.clone());
                }
                None
            }
            RuleFieldInput::Valid { value, ranges } => {
                if let Some((expected, origin)) = &active_set {
                    rule_by.insert(field.key.clone(), origin.clone());
                    if record_values_match(value, expected) {
                        sources.insert(
                            field.key.clone(),
                            RecordPropertySource::Typed,
                        );
                        Some(value.clone())
                    } else {
                        let msg = format!(
                            "choice rule {} sets `{}` to `{}`, contradicting `{}`",
                            origin.display_pair(),
                            field.key,
                            format_value(field, expected, today),
                            format_value(field, value, today),
                        );
                        invalid.push(rule_diagnostic(
                            record_type,
                            field,
                            RecordDiagnosticCode::RuleMismatch,
                            msg,
                            ranges.clone(),
                        ));
                        invalid_keys.insert(field.key.clone());
                        None
                    }
                } else {
                    sources
                        .insert(field.key.clone(), RecordPropertySource::Typed);
                    Some(value.clone())
                }
            }
            RuleFieldInput::Absent => {
                if let Some((expected, origin)) = active_set {
                    // Active `set` overrides any `default:` on the target.
                    rule_by.insert(field.key.clone(), origin);
                    sources
                        .insert(field.key.clone(), RecordPropertySource::Rule);
                    Some(expected)
                } else if let Some(default) = &field.default {
                    if matches!(default, RecordValue::List(items) if items.is_empty())
                    {
                        None
                    } else {
                        match resolve_value_dates_or_none(default, today) {
                            Some(resolved) => {
                                sources.insert(
                                    field.key.clone(),
                                    RecordPropertySource::Default,
                                );
                                Some(resolved)
                            }
                            None => {
                                invalid.push(rule_diagnostic(
                                    record_type,
                                    field,
                                    RecordDiagnosticCode::InvalidDate,
                                    "relative date default cannot be resolved at this date"
                                        .to_owned(),
                                    None,
                                ));
                                invalid_keys.insert(field.key.clone());
                                None
                            }
                        }
                    }
                } else {
                    None
                }
            }
        };

        if let Some(value) = resolved {
            if let Some((choice, origin)) = choice_for_value(field, &value) {
                for (target, target_val) in &choice.rules.set {
                    active_sets.insert(
                        target.clone(),
                        (target_val.clone(), origin.clone()),
                    );
                }
            }
            values.insert(field.key.clone(), value);
        }
    }

    // Resolve `require` obligations after all values (`set` + `default:`) have settled.
    let mut active_requires: BTreeMap<String, RecordRuleOrigin> =
        BTreeMap::new();
    for field in fields {
        let Some(value) = values.get(&field.key) else {
            continue;
        };
        let Some((choice, origin)) = choice_for_value(field, value) else {
            continue;
        };
        for target in &choice.rules.require {
            active_requires
                .entry(target.clone())
                .or_insert_with(|| origin.clone());
        }
    }

    let mut required_fields = BTreeSet::new();
    let mut missing = Vec::new();
    // Completion should ask for a controller before a field whose value it
    // can fill or require. This keeps the next missing-field prompt useful
    // even when the controller appears later in the schema.
    for index in ordered_rule_field_indices(fields) {
        let field = &fields[index];
        let req_origin = active_requires.get(&field.key);
        if field.required || req_origin.is_some() {
            required_fields.insert(field.key.clone());
        }
        if let Some(origin) = req_origin {
            rule_by
                .entry(field.key.clone())
                .or_insert_with(|| origin.clone());
        }
        if invalid_keys.contains(&field.key) {
            continue;
        }
        if !values.contains_key(&field.key)
            && (field.required || req_origin.is_some())
        {
            missing.push(field.key.clone());
            if req_origin.is_some() && !field.required {
                sources.insert(field.key.clone(), RecordPropertySource::Rule);
            }
        }
    }

    CreateRuleEval {
        values,
        sources,
        rule_by,
        required_fields,
        missing,
        invalid,
        invalid_keys,
    }
}

/// Evaluate hypothetical choice completion state by overriding (or simulating) one
/// scalar choice selection on top of already-collected `base_inputs`.
pub(crate) fn evaluate_hypothetical_choice(
    record_type: &RecordType,
    base_inputs: &[RecordFieldInput],
    override_field: Option<(&str, &str)>,
    today: NaiveDate,
) -> CreateRuleEval {
    let mut combined = base_inputs.to_vec();
    if let Some((field_key, choice_value)) = override_field {
        combined.retain(|input| input.key != field_key);
        combined.push(RecordFieldInput {
            key: field_key.to_owned(),
            state: FieldInputState::SuppliedLiteralValues(vec![
                choice_value.to_owned()
            ]),
            source_range: None,
        });
    }

    let mut map = HashMap::new();
    for field in &record_type.fields {
        let entry = match super::plan::combine_field_inputs(
            field,
            &combined,
            &record_type.id,
        ) {
            Ok(state) => {
                match super::schema::validate_field_input(field, &state, today)
                {
                    Ok(super::schema::ValidatedFieldInput::Value(val)) => {
                        match resolve_value_dates_or_none(&val, today) {
                            Some(resolved) => RuleFieldInput::Valid {
                                value: resolved,
                                ranges: None,
                            },
                            None => RuleFieldInput::Invalid,
                        }
                    }
                    Ok(super::schema::ValidatedFieldInput::Empty) => {
                        RuleFieldInput::SuppliedEmpty { ranges: None }
                    }
                    Ok(super::schema::ValidatedFieldInput::Absent) => {
                        RuleFieldInput::Absent
                    }
                    Err(_) => RuleFieldInput::Invalid,
                }
            }
            Err(_) => RuleFieldInput::Invalid,
        };
        map.insert(field.key.clone(), entry);
    }

    evaluate_create_rules(record_type, &map, today)
}

/// Evaluate a hypothetical choice candidate against an existing record and
/// its in-progress update fields. A changed source uses update cascade rules,
/// while an unchanged source preserves the existing target value.
pub(crate) fn evaluate_hypothetical_update_choice(
    record_type: &RecordType,
    currents: &BTreeMap<String, Option<RecordValue>>,
    base_inputs: &[RecordFieldInput],
    override_field: (&str, &str),
    today: NaiveDate,
) -> UpdateRuleEval {
    let (field_key, choice_value) = override_field;
    let mut combined = base_inputs.to_vec();
    combined.retain(|input| input.key != field_key);
    combined.push(RecordFieldInput {
        key: field_key.to_owned(),
        state: FieldInputState::SuppliedLiteralValues(vec![
            choice_value.to_owned()
        ]),
        source_range: None,
    });

    let mut inputs = HashMap::new();
    for field in &record_type.fields {
        let value = match super::plan::combine_field_inputs(
            field,
            &combined,
            &record_type.id,
        ) {
            Ok(state) => {
                match super::schema::validate_field_input(field, &state, today)
                {
                    Ok(super::schema::ValidatedFieldInput::Value(value)) => {
                        match resolve_value_dates_or_none(&value, today) {
                            Some(value) => RuleFieldInput::Valid {
                                value,
                                ranges: None,
                            },
                            None => RuleFieldInput::Invalid,
                        }
                    }
                    Ok(super::schema::ValidatedFieldInput::Empty) => {
                        RuleFieldInput::SuppliedEmpty { ranges: None }
                    }
                    Ok(super::schema::ValidatedFieldInput::Absent) => {
                        RuleFieldInput::Absent
                    }
                    Err(_) => RuleFieldInput::Invalid,
                }
            }
            Err(_) => RuleFieldInput::Invalid,
        };
        inputs.insert(field.key.clone(), value);
    }
    evaluate_update_rules(record_type, currents, &inputs, today)
}

/// Evaluate update-time choice rules given validated disk `currents` and caller
/// `inputs`. Handles auto-cascade on choice changes, `record_rule_locked` on
/// direct edits/clears of locked targets, `record_rule_mismatch` on explicit
/// contradictions alongside choice changes, optional source clears, and preserving
/// historical drift on unrelated edits.
pub(crate) fn evaluate_update_rules(
    record_type: &RecordType,
    currents: &BTreeMap<String, Option<RecordValue>>,
    inputs: &HashMap<String, RuleFieldInput>,
    today: NaiveDate,
) -> UpdateRuleEval {
    let fields = &record_type.fields;
    let order = set_topo_order(fields);

    let mut post_values: BTreeMap<String, RecordValue> = BTreeMap::new();
    let mut cascaded: BTreeMap<String, RecordValue> = BTreeMap::new();
    let mut rule_by: BTreeMap<String, RecordRuleOrigin> = BTreeMap::new();
    let mut locked_fields: BTreeSet<String> = BTreeSet::new();
    let mut cleared_missing: BTreeSet<String> = BTreeSet::new();
    let mut invalid = Vec::new();
    let mut invalid_keys = BTreeSet::new();
    let mut warnings = Vec::new();

    // Tuple tracked as `target -> (expected, origin, controller_changed)`.
    let mut active_sets: BTreeMap<
        String,
        (RecordValue, RecordRuleOrigin, bool),
    > = BTreeMap::new();

    for idx in order {
        let field = &fields[idx];
        let input = inputs.get(&field.key).unwrap_or(&RuleFieldInput::Absent);
        let pre_val = currents.get(&field.key).and_then(|val| val.as_ref());
        let active_set = active_sets.get(&field.key).cloned();

        let post_val: Option<RecordValue> = match input {
            RuleFieldInput::Invalid => {
                invalid_keys.insert(field.key.clone());
                if let Some((_, origin, controller_changed)) = active_set {
                    rule_by.insert(field.key.clone(), origin);
                    if !controller_changed {
                        locked_fields.insert(field.key.clone());
                    }
                }
                None
            }
            RuleFieldInput::SuppliedEmpty { ranges } => {
                if let Some((expected, origin, controller_changed)) = active_set
                {
                    rule_by.insert(field.key.clone(), origin.clone());
                    if controller_changed {
                        let msg = format!(
                            "choice rule {} sets `{}` to `{}`; field cannot be cleared",
                            origin.display_pair(),
                            field.key,
                            format_value(field, &expected, today),
                        );
                        invalid.push(rule_diagnostic(
                            record_type,
                            field,
                            RecordDiagnosticCode::RuleMismatch,
                            msg,
                            ranges.clone(),
                        ));
                        invalid_keys.insert(field.key.clone());
                    } else {
                        locked_fields.insert(field.key.clone());
                        let msg = format!(
                            "field `{}` is locked to `{}` by choice rule {}; change `{}` first",
                            field.key,
                            format_value(field, &expected, today),
                            origin.display_pair(),
                            origin.field,
                        );
                        invalid.push(rule_diagnostic(
                            record_type,
                            field,
                            RecordDiagnosticCode::RuleLocked,
                            msg,
                            ranges.clone(),
                        ));
                        invalid_keys.insert(field.key.clone());
                    }
                }
                None
            }
            RuleFieldInput::Valid { value, ranges } => {
                if let Some((expected, origin, controller_changed)) = active_set
                {
                    rule_by.insert(field.key.clone(), origin.clone());
                    if record_values_match(value, &expected) {
                        if !controller_changed {
                            locked_fields.insert(field.key.clone());
                        }
                        Some(value.clone())
                    } else if controller_changed {
                        let msg = format!(
                            "choice rule {} sets `{}` to `{}`, contradicting `{}`",
                            origin.display_pair(),
                            field.key,
                            format_value(field, &expected, today),
                            format_value(field, value, today),
                        );
                        invalid.push(rule_diagnostic(
                            record_type,
                            field,
                            RecordDiagnosticCode::RuleMismatch,
                            msg,
                            ranges.clone(),
                        ));
                        invalid_keys.insert(field.key.clone());
                        None
                    } else {
                        locked_fields.insert(field.key.clone());
                        let msg = format!(
                            "field `{}` is locked to `{}` by choice rule {}; change `{}` first",
                            field.key,
                            format_value(field, &expected, today),
                            origin.display_pair(),
                            origin.field,
                        );
                        invalid.push(rule_diagnostic(
                            record_type,
                            field,
                            RecordDiagnosticCode::RuleLocked,
                            msg,
                            ranges.clone(),
                        ));
                        invalid_keys.insert(field.key.clone());
                        None
                    }
                } else {
                    Some(value.clone())
                }
            }
            RuleFieldInput::Absent => {
                if let Some((expected, origin, controller_changed)) = active_set
                {
                    rule_by.insert(field.key.clone(), origin.clone());
                    if controller_changed {
                        // Auto-cascade omitted target on controlling choice change.
                        if pre_val.is_none_or(|cur| {
                            !record_values_match(cur, &expected)
                        }) {
                            cascaded
                                .insert(field.key.clone(), expected.clone());
                        }
                        Some(expected)
                    } else {
                        // Unchanged active rule locks direct edits and leaves
                        // pre-existing persisted drift untouched with a warning.
                        locked_fields.insert(field.key.clone());
                        match pre_val {
                            None => {
                                warnings.push(rule_diagnostic(
                                    record_type,
                                    field,
                                    RecordDiagnosticCode::RuleMismatch,
                                    format!(
                                        "choice rule {} sets `{}` to `{}`, but field is missing",
                                        origin.display_pair(),
                                        field.key,
                                        format_value(field, &expected, today),
                                    ),
                                    None,
                                ));
                            }
                            Some(cur)
                                if !record_values_match(cur, &expected) =>
                            {
                                warnings.push(rule_diagnostic(
                                    record_type,
                                    field,
                                    RecordDiagnosticCode::RuleMismatch,
                                    format!(
                                        "choice rule {} expects `{}` (currently `{}`)",
                                        origin.display_pair(),
                                        format_value(field, &expected, today),
                                        format_value(field, cur, today),
                                    ),
                                    None,
                                ));
                            }
                            Some(_) => {}
                        }
                        pre_val.cloned()
                    }
                } else {
                    pre_val.cloned()
                }
            }
        };

        if let Some(value) = post_val {
            let pre_tok = pre_val.and_then(|val| choice_token(field, val));
            let post_tok = choice_token(field, &value);
            let choice_changed = pre_tok != post_tok;
            if let Some((choice, origin)) = choice_for_value(field, &value) {
                for (target, target_val) in &choice.rules.set {
                    active_sets.insert(
                        target.clone(),
                        (target_val.clone(), origin.clone(), choice_changed),
                    );
                }
            }
            post_values.insert(field.key.clone(), value);
        }
    }

    // Collect pre-existing active requires vs post-update active requires to
    // distinguish newly introduced missing fields / explicit clears from
    // pre-existing drift left untouched during unrelated edits.
    let pre_requires = collect_requires(fields, |key| {
        currents.get(key).and_then(Option::as_ref)
    });
    let post_requires = collect_requires(fields, |key| post_values.get(key));

    let mut required_fields = BTreeSet::new();
    let mut missing_targets = Vec::new();
    for field in fields {
        let req_origin = post_requires.get(&field.key);
        if field.required || req_origin.is_some() {
            required_fields.insert(field.key.clone());
        }
        if let Some(origin) = req_origin {
            rule_by
                .entry(field.key.clone())
                .or_insert_with(|| origin.clone());
        }
        if invalid_keys.contains(&field.key) {
            continue;
        }
        let Some(origin) = req_origin else {
            continue;
        };
        if post_values.contains_key(&field.key) {
            continue;
        }
        // Conditional `require` target is empty/absent post-update.
        let input = inputs.get(&field.key).unwrap_or(&RuleFieldInput::Absent);
        let explicitly_cleared =
            matches!(input, RuleFieldInput::SuppliedEmpty { .. });
        let was_required_before =
            field.required || pre_requires.contains_key(&field.key);

        if explicitly_cleared || !was_required_before {
            if !field.required {
                missing_targets.push(field.key.clone());
                if explicitly_cleared {
                    cleared_missing.insert(field.key.clone());
                }
            }
        } else if !field.required {
            // Unrelated edit on already-drifted record: preserve without failing.
            warnings.push(rule_diagnostic(
                record_type,
                field,
                RecordDiagnosticCode::RuleFieldRequired,
                format!(
                    "choice rule {} requires field `{}`",
                    origin.display_pair(),
                    field.key,
                ),
                None,
            ));
        }
    }

    UpdateRuleEval {
        post_values,
        cascaded,
        required_fields,
        rule_by,
        locked_fields,
        missing_targets,
        cleared_missing,
        invalid,
        invalid_keys,
        warnings,
    }
}

/// Evaluate rule diagnostics for an already-stored record on disk without
/// simulating unpersisted fills.
pub(crate) fn check_stored_rules(
    record_type: &RecordType,
    stored_values: &BTreeMap<String, RecordValue>,
    syntax_invalid_fields: &HashSet<String>,
    today: NaiveDate,
) -> Vec<RecordDiagnostic> {
    let mut diagnostics = Vec::new();
    let mut set_targets: BTreeMap<String, (RecordValue, RecordRuleOrigin)> =
        BTreeMap::new();
    let mut req_targets: BTreeMap<String, RecordRuleOrigin> = BTreeMap::new();

    for field in &record_type.fields {
        let Some(value) = stored_values.get(&field.key) else {
            continue;
        };
        let Some((choice, origin)) = choice_for_value(field, value) else {
            continue;
        };
        for (target, expected) in &choice.rules.set {
            set_targets
                .entry(target.clone())
                .or_insert_with(|| (expected.clone(), origin.clone()));
        }
        for target in &choice.rules.require {
            req_targets
                .entry(target.clone())
                .or_insert_with(|| origin.clone());
        }
    }

    for field in &record_type.fields {
        if let Some((expected, origin)) = set_targets.get(&field.key)
            && !syntax_invalid_fields.contains(&field.key)
        {
            match stored_values.get(&field.key) {
                None => diagnostics.push(rule_diagnostic(
                    record_type,
                    field,
                    RecordDiagnosticCode::RuleMismatch,
                    format!(
                        "choice {} sets `{}` to `{}`; field is missing or empty",
                        origin.display_pair(),
                        field.key,
                        format_value(field, expected, today),
                    ),
                    None,
                )),
                Some(actual) if !record_values_match(actual, expected) => {
                    diagnostics.push(rule_diagnostic(
                        record_type,
                        field,
                        RecordDiagnosticCode::RuleMismatch,
                        format!(
                            "choice {} sets `{}` to `{}`, found `{}`",
                            origin.display_pair(),
                            field.key,
                            format_value(field, expected, today),
                            format_value(field, actual, today),
                        ),
                        None,
                    ));
                }
                Some(_) => {}
            }
        }

        if let Some(origin) = req_targets.get(&field.key)
            && !field.required
            && !syntax_invalid_fields.contains(&field.key)
            && !stored_values.contains_key(&field.key)
        {
            diagnostics.push(rule_diagnostic(
                record_type,
                field,
                RecordDiagnosticCode::RuleFieldRequired,
                format!(
                    "choice {} requires field `{}`",
                    origin.display_pair(),
                    field.key,
                ),
                None,
            ));
        }
    }

    diagnostics
}

/// Inspect a stored record's rule state (`rule_by`, effective `required_fields`,
/// `locked_fields`) without simulating fills, for display in `bob records show`.
pub(crate) fn inspect_stored_rules(
    record_type: &RecordType,
    stored_values: &BTreeMap<String, RecordValue>,
) -> StoredRuleInspection {
    let mut rule_by: BTreeMap<String, RecordRuleOrigin> = BTreeMap::new();
    let mut locked_fields: BTreeSet<String> = BTreeSet::new();
    let mut required_fields: BTreeSet<String> = BTreeSet::new();

    for field in &record_type.fields {
        if field.required {
            required_fields.insert(field.key.clone());
        }
    }
    for field in &record_type.fields {
        let Some(value) = stored_values.get(&field.key) else {
            continue;
        };
        let Some((choice, origin)) = choice_for_value(field, value) else {
            continue;
        };
        for target in choice.rules.set.keys() {
            locked_fields.insert(target.clone());
            rule_by.insert(target.clone(), origin.clone());
        }
        for target in &choice.rules.require {
            required_fields.insert(target.clone());
            rule_by
                .entry(target.clone())
                .or_insert_with(|| origin.clone());
        }
    }

    StoredRuleInspection {
        rule_by,
        locked_fields,
        required_fields,
    }
}

/// Read-only summary of stored rule obligations and origins on a record.
#[derive(Debug, Clone, Default)]
pub(crate) struct StoredRuleInspection {
    pub(crate) rule_by: BTreeMap<String, RecordRuleOrigin>,
    pub(crate) locked_fields: BTreeSet<String>,
    pub(crate) required_fields: BTreeSet<String>,
}

/// Convert a typed `RecordValue` back to a literal [`RecordFieldInput`] for
/// frontmatter rendering and updates without comma splitting.
pub(crate) fn record_value_to_input(
    key: &str,
    value: &RecordValue,
) -> RecordFieldInput {
    let literals = match value {
        RecordValue::Scalar(scalar) => vec![scalar_to_literal(scalar)],
        RecordValue::List(items) => {
            items.iter().map(scalar_to_literal).collect()
        }
    };
    RecordFieldInput {
        key: key.to_owned(),
        state: FieldInputState::SuppliedLiteralValues(literals),
        source_range: None,
    }
}

/// Normalized comparison between two typed `RecordValue`s.
pub(crate) fn record_values_match(
    left: &RecordValue,
    right: &RecordValue,
) -> bool {
    match (left, right) {
        (RecordValue::Scalar(a), RecordValue::Scalar(b)) => scalars_match(a, b),
        (RecordValue::List(a), RecordValue::List(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(x, y)| scalars_match(x, y))
        }
        _ => false,
    }
}

fn scalars_match(left: &RecordScalar, right: &RecordScalar) -> bool {
    match (left, right) {
        (RecordScalar::Number(a), RecordScalar::Number(b)) => a == b,
        _ => left == right,
    }
}

fn scalar_to_literal(scalar: &RecordScalar) -> String {
    scalar_text(scalar, None)
}

fn collect_requires<'a>(
    fields: &[RecordField],
    lookup: impl Fn(&str) -> Option<&'a RecordValue>,
) -> BTreeMap<String, RecordRuleOrigin> {
    let mut out = BTreeMap::new();
    for field in fields {
        let Some(value) = lookup(&field.key) else {
            continue;
        };
        let Some((choice, origin)) = choice_for_value(field, value) else {
            continue;
        };
        for target in &choice.rules.require {
            out.entry(target.clone()).or_insert_with(|| origin.clone());
        }
    }
    out
}

fn choice_token<'a>(
    field: &'a RecordField,
    value: &'a RecordValue,
) -> Option<&'a str> {
    if field.list || !matches!(field.kind, FieldKind::Choices(_)) {
        return None;
    }
    match value {
        RecordValue::Scalar(RecordScalar::Choice(token)) => {
            Some(token.as_str())
        }
        _ => None,
    }
}

fn choice_for_value<'a>(
    field: &'a RecordField,
    value: &RecordValue,
) -> Option<(&'a RecordChoice, RecordRuleOrigin)> {
    if field.list {
        return None;
    }
    let FieldKind::Choices(choices) = &field.kind else {
        return None;
    };
    let RecordValue::Scalar(RecordScalar::Choice(token)) = value else {
        return None;
    };
    let choice = choices.iter().find(|choice| choice.value == *token)?;
    if choice.rules.is_empty() {
        return None;
    }
    let origin = RecordRuleOrigin::from_field_choice(field, choice);
    Some((choice, origin))
}

fn resolve_value_dates_or_none(
    value: &RecordValue,
    today: NaiveDate,
) -> Option<RecordValue> {
    match value {
        RecordValue::Scalar(scalar) => {
            resolve_scalar_date(scalar, today).map(RecordValue::Scalar)
        }
        RecordValue::List(items) => items
            .iter()
            .map(|scalar| resolve_scalar_date(scalar, today))
            .collect::<Option<Vec<_>>>()
            .map(RecordValue::List),
    }
}

fn resolve_scalar_date(
    scalar: &RecordScalar,
    today: NaiveDate,
) -> Option<RecordScalar> {
    match scalar {
        RecordScalar::Date(date) => date
            .resolve(today)
            .map(|d| RecordScalar::Date(RecordDate::Resolved(d))),
        other => Some(other.clone()),
    }
}

fn format_value(
    _field: &RecordField,
    value: &RecordValue,
    today: NaiveDate,
) -> String {
    match value {
        RecordValue::Scalar(scalar) => scalar_text(scalar, Some(today)),
        RecordValue::List(items) => items
            .iter()
            .map(|scalar| scalar_text(scalar, Some(today)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn scalar_text(
    scalar: &RecordScalar,
    resolve_today: Option<NaiveDate>,
) -> String {
    match scalar {
        RecordScalar::Text(text)
        | RecordScalar::Choice(text)
        | RecordScalar::Link(text) => text.clone(),
        RecordScalar::Date(RecordDate::Resolved(date)) => {
            date.format("%Y-%m-%d").to_string()
        }
        RecordScalar::Date(date) => match resolve_today {
            Some(today) => date
                .resolve(today)
                .map(|d| d.format("%Y-%m-%d").to_string())
                .unwrap_or_default(),
            None => match date {
                RecordDate::Today => "today".to_owned(),
                RecordDate::Yesterday => "yesterday".to_owned(),
                RecordDate::Resolved(d) => d.format("%Y-%m-%d").to_string(),
            },
        },
        RecordScalar::Url(url) => url.to_string(),
        RecordScalar::Number(number) => {
            if *number == 0.0 {
                "0".to_owned()
            } else {
                number.to_string()
            }
        }
    }
}

fn rule_diagnostic(
    record_type: &RecordType,
    field: &RecordField,
    code: RecordDiagnosticCode,
    message: String,
    source_ranges: Option<Vec<Range<usize>>>,
) -> RecordDiagnostic {
    RecordDiagnostic {
        code,
        config_path: None,
        record_type: Some(record_type.id.clone()),
        field: Some(field.key.clone()),
        message,
        suggestions: Vec::new(),
        allowed_keys: Vec::new(),
        source_ranges,
        file_path: None,
        line_number: None,
        key_path: None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use chrono::NaiveDate;

    use super::{
        evaluate_hypothetical_choice, ordered_rule_field_indices,
        RecordPropertySource,
    };
    use crate::native::records::schema::{
        parse_records_config, FieldInputState, RecordDiagnosticCode,
        RecordFieldInput, RecordScalar, RecordValue,
    };

    const TODAY: NaiveDate = match NaiveDate::from_ymd_opt(2026, 11, 8) {
        Some(date) => date,
        None => panic!("valid test date"),
    };

    fn input(key: &str, value: &str) -> RecordFieldInput {
        RecordFieldInput {
            key: key.to_owned(),
            state: FieldInputState::SuppliedValues(vec![value.to_owned()]),
            source_range: None,
        }
    }

    #[test]
    fn ordering_and_evaluation_are_field_and_input_order_independent() {
        // Note: downstream targets `depth` and `badge` are declared AHEAD of
        // controlling field `kind`, and `kind` itself has `default: deep`.
        let yaml_forward = r#"
records:
  item:
    dir: items
    label: Item
    fields:
      badge: {default: none}
      depth:
        default: shallow
        values:
          shallow: Shallow
          deep_mode:
            label: Deep
            rules:
              set: {badge: gold}
              require: [url]
      url: {values: url}
      kind:
        default: essay
        values:
          essay:
            label: Essay
            rules:
              set: {depth: deep_mode}
"#;
        let yaml_reverse = r#"
records:
  item:
    dir: items
    label: Item
    fields:
      kind:
        default: essay
        values:
          essay:
            label: Essay
            rules:
              set: {depth: deep_mode}
      url: {values: url}
      depth:
        default: shallow
        values:
          shallow: Shallow
          deep_mode:
            label: Deep
            rules:
              set: {badge: gold}
              require: [url]
      badge: {default: none}
"#;
        let fwd =
            parse_records_config(yaml_forward, Path::new("/c.yml")).unwrap();
        let rev =
            parse_records_config(yaml_reverse, Path::new("/c.yml")).unwrap();
        let rt_fwd = fwd.record_type("item").unwrap();
        let rt_rev = rev.record_type("item").unwrap();

        let order_fwd: Vec<&str> = ordered_rule_field_indices(&rt_fwd.fields)
            .into_iter()
            .map(|idx| rt_fwd.fields[idx].key.as_str())
            .collect();
        let kind_pos = order_fwd.iter().position(|k| *k == "kind").unwrap();
        let depth_pos = order_fwd.iter().position(|k| *k == "depth").unwrap();
        let badge_pos = order_fwd.iter().position(|k| *k == "badge").unwrap();
        let url_pos = order_fwd.iter().position(|k| *k == "url").unwrap();
        assert!(kind_pos < depth_pos && depth_pos < badge_pos);
        assert!(depth_pos < url_pos);

        let eval_a = evaluate_hypothetical_choice(
            rt_fwd,
            &[input("url", "https://example.com")],
            None,
            TODAY,
        );
        let eval_b = evaluate_hypothetical_choice(
            rt_rev,
            &[input("url", "https://example.com")],
            None,
            TODAY,
        );
        assert_eq!(eval_a.values, eval_b.values);
        assert_eq!(eval_a.sources, eval_b.sources);
        assert_eq!(eval_a.missing, eval_b.missing);
        assert_eq!(
            eval_a.values.get("badge"),
            Some(&RecordValue::Scalar(RecordScalar::Text("gold".to_owned())))
        );
        assert_eq!(
            eval_a.sources.get("depth"),
            Some(&RecordPropertySource::Rule)
        );
        assert_eq!(
            eval_a.sources.get("badge"),
            Some(&RecordPropertySource::Rule)
        );
        assert!(eval_a.missing.is_empty());

        // Without `url`, conditional `require` marks `url` missing.
        let eval_missing = evaluate_hypothetical_choice(
            rt_fwd,
            &[],
            Some(("kind", "essay")),
            TODAY,
        );
        assert_eq!(eval_missing.missing, vec!["url".to_owned()]);
        assert_eq!(
            eval_missing.rule_by.get("url").map(|o| o.display_pair()),
            Some("depth=deep_mode".to_owned())
        );

        // Explicit contradiction on `badge` fails with RuleMismatch regardless of order.
        let mismatch = evaluate_hypothetical_choice(
            rt_fwd,
            &[
                input("badge", "silver"),
                input("url", "https://example.com"),
            ],
            None,
            TODAY,
        );
        assert_eq!(mismatch.invalid.len(), 1);
        assert_eq!(
            mismatch.invalid[0].code,
            RecordDiagnosticCode::RuleMismatch
        );
    }
}
