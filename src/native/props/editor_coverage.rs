//! Parity guard between authored property-card keys and their edit routes.
//!
//! Area, Project, Reference, and Prose keys come from `settings::for_kind`.
//! Notebook has no species-specific typed settings contract yet, so its
//! current authored keys live in an explicit legacy inventory in `families()`.
//! Replace that inventory with the contract's keys when `settings::for_kind`
//! covers that species. A generic Property Editor `prop.set` route is not that
//! contract, and the Prose numbering command is not an accepted album/props op.
//!
//! Notebook's displayed title is opening H1, then alias/stem; it is not an
//! authored Notebook `title:` setting. Generic `created`, `aliases`, `tags`,
//! and `template` remain generic. Generated extraction metadata is not a new
//! authored setting.

use crate::native::{
    albums::{self, update::protocol::ALBUM_UPDATE_OP_NAMES},
    props::{
        contract::settings, protocol::PROPS_UPDATE_OP_NAMES, roles::NoteKind,
    },
    records::schema::{ALBUM_RECORD_KEYS, CHOICE_ENTRY_KEYS, FIELD_KEYS},
};

const CLASSIFICATION_GUIDANCE: &str = "give it a typed `=` editor op, or mark it Deferred with a filed task bead and a read-only row; see decisions:card-editors-cover-authored-type-fields";

const FOLLOW_UPS: &[&str] = &[
    "album-summary-emoji-ops",
    "album-index-group-by-op",
    "album-tracks-op",
    "album-index-by-facets-ops",
    "record-title-op",
    "prose-notebook-contracts",
    "bank-account-edits",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Coverage {
    Op(&'static str),
    Derived(&'static str),
    Identity(&'static str),
    /// A command of its own makes the change, and `=` runs it.
    Command(&'static str),
    Migration,
    Generic,
    Deferred(&'static str),
}

const CLASSIFICATIONS: &[(&str, &str, Coverage)] = &[
    // Mapping-key identity and the field kind (the scalar form of `values`)
    // are migration concerns, not properties that can be changed in place.
    ("field_identity", "key", Coverage::Migration),
    ("field_identity", "kind", Coverage::Migration),
    ("field", "required", Coverage::Op("field.set")),
    ("field", "values", Coverage::Op("choice.set")),
    ("field", "list", Coverage::Migration),
    ("field", "default", Coverage::Op("field.set")),
    ("field", "suggest", Coverage::Op("field.set")),
    ("field", "label", Coverage::Op("field.set")),
    ("field", "description", Coverage::Op("field.set")),
    ("field", "min", Coverage::Op("field.set")),
    ("field", "max", Coverage::Op("field.set")),
    ("field", "numbered", Coverage::Op("field.set")),
    ("field", "always_sets", Coverage::Op("field.set")),
    ("record", "noun", Coverage::Migration),
    ("record", "label", Coverage::Op("album.set")),
    ("record", "plural", Coverage::Op("album.set")),
    ("record", "dated_notes", Coverage::Op("album.set")),
    ("record", "fields", Coverage::Op("field.add")),
    ("record", "legacy", Coverage::Migration),
    ("choice", "label", Coverage::Op("choice.set")),
    ("choice", "parent", Coverage::Op("choice.set")),
    ("choice", "description", Coverage::Op("choice.set")),
    ("choice", "rules", Coverage::Op("choice.set")),
    ("album", "parent", Coverage::Identity("album residence")),
    (
        "album",
        "emoji",
        Coverage::Deferred("album-summary-emoji-ops"),
    ),
    ("album", "created", Coverage::Generic),
    (
        "album",
        "index_by",
        Coverage::Deferred("album-index-by-facets-ops"),
    ),
    ("album", "walk_by", Coverage::Op("walk_by.set")),
    (
        "album",
        "index_group_by",
        Coverage::Deferred("album-index-group-by-op"),
    ),
    (
        "album",
        "summary",
        Coverage::Deferred("album-summary-emoji-ops"),
    ),
    ("album", "title", Coverage::Identity("album title")),
    ("album", "record", Coverage::Op("field.add")),
    (
        "album",
        "index_facets",
        Coverage::Deferred("album-index-by-facets-ops"),
    ),
    ("album", "tracks", Coverage::Deferred("album-tracks-op")),
    ("album", "prose", Coverage::Op("prose.set")),
    ("props.area", "summary", Coverage::Op("setting.set")),
    ("props.area", "parent", Coverage::Op("setting.set")),
    ("props.area", "color", Coverage::Op("setting.set")),
    ("props.area", "task_type", Coverage::Op("setting.set")),
    ("props.area", "theme", Coverage::Op("setting.set")),
    ("props.area", "offclock", Coverage::Op("setting.set")),
    ("props.area", "offclock_types", Coverage::Op("setting.set")),
    ("props.area", "ready_cap", Coverage::Op("setting.set")),
    ("props.area", "task_refresh", Coverage::Op("setting.set")),
    (
        "props.area",
        "project_name_aliases",
        Coverage::Op("setting.set"),
    ),
    (
        "props.area",
        "agent_instructions",
        Coverage::Op("setting.set"),
    ),
    (
        "props.area",
        "idea_note",
        Coverage::Command("bob ideas enable"),
    ),
    ("props.project", "parent", Coverage::Op("setting.set")),
    ("props.project", "color", Coverage::Op("setting.set")),
    ("props.project", "task_type", Coverage::Op("setting.set")),
    ("props.project", "theme", Coverage::Op("setting.set")),
    ("props.project", "offclock", Coverage::Op("setting.set")),
    (
        "props.project",
        "offclock_types",
        Coverage::Op("setting.set"),
    ),
    ("props.project", "root", Coverage::Op("setting.set")),
    ("props.project", "ready_cap", Coverage::Op("setting.set")),
    ("props.project", "task_refresh", Coverage::Op("setting.set")),
    (
        "props.project",
        "project_name_aliases",
        Coverage::Op("setting.set"),
    ),
    (
        "props.project",
        "agent_instructions",
        Coverage::Op("setting.set"),
    ),
    (
        "props.project",
        "idea_note",
        Coverage::Command("bob ideas enable"),
    ),
    ("props.reference", "title", Coverage::Op("setting.set")),
    ("props.reference", "summary", Coverage::Op("setting.set")),
    ("props.reference", "author", Coverage::Op("setting.set")),
    ("props.reference", "published", Coverage::Op("setting.set")),
    ("props.reference", "source_url", Coverage::Op("setting.set")),
    ("props.reference", "url", Coverage::Op("setting.set")),
    ("props.reference", "aliases", Coverage::Op("setting.set")),
    (
        "props.reference",
        "status",
        Coverage::Derived("reading task"),
    ),
    (
        "props.reference",
        "parent",
        Coverage::Identity("bob ref reparent"),
    ),
    ("props.prose", "title", Coverage::Op("setting.set")),
    ("props.prose", "summary", Coverage::Op("setting.set")),
    ("props.prose", "parent", Coverage::Op("setting.set")),
    (
        "props.prose",
        "section_numbers",
        Coverage::Op("setting.set"),
    ),
    (
        "props.notebook",
        "summary",
        Coverage::Deferred("prose-notebook-contracts"),
    ),
    (
        "props.notebook",
        "parent",
        Coverage::Deferred("prose-notebook-contracts"),
    ),
];

/// Authored Notebook settings with no `settings::for_kind` contract yet.
const NOTEBOOK_LEGACY_KEYS: &[&str] = &["summary", "parent"];

struct Family {
    name: String,
    keys: Vec<String>,
}

fn family(name: &str, keys: &[&str]) -> Family {
    Family {
        name: name.to_owned(),
        keys: keys.iter().map(|key| (*key).to_owned()).collect(),
    }
}

fn settings_family(kind: NoteKind) -> &'static str {
    match kind {
        NoteKind::Area => "props.area",
        NoteKind::Project => "props.project",
        NoteKind::Reference => "props.reference",
        NoteKind::Prose => "props.prose",
        _ => unreachable!("only settings contract species are included"),
    }
}

fn settings_kind_for_family(family: &str) -> Option<NoteKind> {
    [
        NoteKind::Area,
        NoteKind::Project,
        NoteKind::Reference,
        NoteKind::Prose,
    ]
    .into_iter()
    .find(|kind| settings_family(*kind) == family)
}

fn families() -> Vec<Family> {
    let mut families = vec![
        family("field_identity", &["key", "kind"]),
        family("field", FIELD_KEYS),
        family("record", ALBUM_RECORD_KEYS),
        family("choice", CHOICE_ENTRY_KEYS),
        family("album", albums::ALBUM_FRONTMATTER_KEYS),
    ];

    for kind in [
        NoteKind::Area,
        NoteKind::Project,
        NoteKind::Reference,
        NoteKind::Prose,
    ] {
        let keys = settings::for_kind(kind)
            .iter()
            .flat_map(|setting| setting.keys.iter().copied())
            .collect::<Vec<_>>();
        families.push(family(settings_family(kind), &keys));
    }

    // Explicit until `settings::for_kind` covers this species. Do not invent
    // an empty production settings contract just to feed this guard.
    families.push(family("props.notebook", NOTEBOOK_LEGACY_KEYS));
    families
}

fn family_contains(family: &Family, key: &str) -> bool {
    family.keys.iter().any(|candidate| candidate == key)
}

fn assert_legacy_family(families: &[Family], name: &str, keys: &[&str]) {
    let family = families.iter().find(|family| family.name == name).unwrap_or_else(|| {
        panic!(
            "legacy family `{name}` must stay in families() until a settings::for_kind contract exists"
        )
    });
    for key in keys {
        assert!(
            family_contains(family, key),
            "legacy `{name}.{key}` must stay in the explicit inventory until a settings::for_kind contract exists",
        );
    }
}

#[test]
fn every_authored_property_card_key_has_one_live_editor_classification() {
    let families = families();
    assert_legacy_family(&families, "props.notebook", NOTEBOOK_LEGACY_KEYS);

    for family in &families {
        for key in &family.keys {
            let count = CLASSIFICATIONS
                .iter()
                .filter(|(candidate_family, candidate_key, _)| {
                    *candidate_family == family.name && *candidate_key == key
                })
                .count();
            assert_eq!(
                count,
                1,
                "classify `{}.{}`: {CLASSIFICATION_GUIDANCE}; expected exactly one classification, found {count}",
                family.name,
                key,
            );
        }
    }

    for (family_name, key, coverage) in CLASSIFICATIONS {
        let matching_family = families
            .iter()
            .find(|family| family.name == *family_name)
            .unwrap_or_else(|| {
                panic!(
                    "stale classification `{}.{}`: no authoritative key family exists",
                    family_name, key
                )
            });
        assert!(
            family_contains(matching_family, key),
            "stale classification `{}.{}`: key is absent from its authoritative family",
            family_name,
            key,
        );

        match coverage {
            Coverage::Op(name) => {
                let accepted = if family_name.starts_with("props.") {
                    PROPS_UPDATE_OP_NAMES.contains(name)
                } else {
                    ALBUM_UPDATE_OP_NAMES.contains(name)
                };
                assert!(
                    accepted,
                    "`{}.{}` names unsupported editor op {name:?}",
                    family_name, key,
                );
                if let Some(kind) = settings_kind_for_family(family_name) {
                    let setting = settings::for_key(kind, key).expect(
                        "props family keys come from the settings contract",
                    );
                    assert_eq!(
                        *name, "setting.set",
                        "`{}.{}` needs its typed setting editor operation",
                        family_name, key,
                    );
                    assert_ne!(
                        setting.stage,
                        "read_only",
                        "`{}.{}` has a read-only setting stage but is classified as an editor op",
                        family_name,
                        key,
                    );
                }
            }
            Coverage::Deferred(slug) => assert!(
                FOLLOW_UPS.contains(slug),
                "`{}.{}` refers to unfiled follow-up {slug:?}",
                family_name,
                key,
            ),
            Coverage::Derived(owner) => {
                assert!(!owner.trim().is_empty(), "derived keys need an owner");
                if let Some(kind) = settings_kind_for_family(family_name) {
                    let setting = settings::for_key(kind, key).expect(
                        "props family keys come from the settings contract",
                    );
                    assert_eq!(
                        setting.stage,
                        "read_only",
                        "`{}.{}` is classified as read-only but its `=` setting stage is {:?}",
                        family_name,
                        key,
                        setting.stage,
                    );
                }
            }
            Coverage::Identity(route) => {
                assert!(!route.trim().is_empty(), "identity keys need a route");
                if let Some(kind) = settings_kind_for_family(family_name) {
                    let setting = settings::for_key(kind, key).expect(
                        "props family keys come from the settings contract",
                    );
                    assert_eq!(
                        setting.stage,
                        "read_only",
                        "`{}.{}` is classified as read-only but its `=` setting stage is {:?}",
                        family_name,
                        key,
                        setting.stage,
                    );
                }
            }
            Coverage::Command(command) => {
                assert!(command.starts_with("bob "), "{command:?}");
                let kind = settings_kind_for_family(family_name)
                    .expect("only settings have a command");
                let setting = settings::for_key(kind, key)
                    .expect("props family keys come from the contract");
                assert_eq!(setting.stage, "command", "{family_name}.{key}");
            }
            Coverage::Migration | Coverage::Generic => {}
        }
    }
}
