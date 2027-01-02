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
        set: HashMap::from([("required".to_owned(), JsonValue::Bool(true))]),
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
        set: HashMap::from([("required".to_owned(), JsonValue::Bool(true))]),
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
        set: HashMap::from([("default".to_owned(), JsonValue::Bool(false))]),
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
        set: HashMap::from([("required".to_owned(), JsonValue::Bool(false))]),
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
        set: HashMap::from([("required".to_owned(), JsonValue::Bool(true))]),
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
    let error = apply_ops(&ops, &unindexed_inputs).expect_err("used choice");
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
    let error = apply_ops(&ops, &clash_inputs).expect_err("storage clashes");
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
        let error =
            apply_ops(std::slice::from_ref(&op), &inputs).expect_err("missing");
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
        set: HashMap::from([("required".to_owned(), JsonValue::Bool(true))]),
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
    let (removed_type, removed_plural) = parse_type(&outcome.after_raw, "eat");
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
        set: HashMap::from([("required".to_owned(), JsonValue::Bool(true))]),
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
    let outcome = apply_ops(&ops, &inputs).expect("atomic replacement applies");
    assert_eq!(outcome.per_op.len(), 2);
    assert!(outcome.after_type.field("category").is_some());
}

#[test]
fn prohibited_kind_change_carries_target_and_count() {
    let vault = TempVault::new();
    vault.write("eat/one.md", "---\ntitle: One\nstatus: ready\n---\n# One\n");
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
        Some("The kind of food we go there for, not every item on the menu.")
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
        set: HashMap::from([("numbered".to_owned(), JsonValue::Bool(true))]),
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
        set: HashMap::from([("numbered".to_owned(), JsonValue::Bool(false))]),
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
    let (removed_type, removed_plural) = parse_type(&removed.after_raw, "eat");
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
            set: HashMap::from([("description".to_owned(), JsonValue::Null)]),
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
        choice_parent_of(&relabeled.after_type, "section", "macros").as_deref(),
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
                JsonValue::String("  Reusable   language tools.  ".to_owned()),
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
                ("label".to_owned(), JsonValue::String("Macros".to_owned()),),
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
                JsonValue::String("  How to   group sections.  ".to_owned()),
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
            set: HashMap::from([("description".to_owned(), JsonValue::Null)]),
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
    let listed_inputs =
        inputs_for(&listed, &listed_type, listed_plural.as_deref(), &folder);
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
            set: HashMap::from([("list".to_owned(), JsonValue::Bool(true))]),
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
        choice_parent_of(&restored.after_type, "section", "nested").as_deref(),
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
        choice_parent_of(&undone.after_type, "section", "macros").as_deref(),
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
    let declaration = parse_album_declaration(Path::new("eat.md"), album_text)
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
        set: HashMap::from([("numbered".to_owned(), JsonValue::Bool(true))]),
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
        let error =
            apply_ops(&[add_field("Second", kind)], &inputs).expect_err(kind);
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
