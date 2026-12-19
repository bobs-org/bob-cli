//! `prose.set` and the locks it turns on.
//!
//! Binding an album to a prose note adds whatever the beat contract lacks in
//! the same operation. While the binding stands, the contract can't be
//! removed. Whether the note exists, is prose, and is free needs the vault,
//! so [`super::plan`] decides that on the edited album.

use serde_yaml::{Mapping, Value as YamlValue};

use super::{
    ops::{
        choice_children_in_map, choice_exists_in_map, choice_order,
        choice_yaml, count_for, count_newly_invalid, field_from_raw,
        field_kind_name, field_mapping, field_order, filled_for, insert_choice,
        insert_field_mapping, mapping_bool, remove_choice, remove_field,
        write_field_order, ApplyInputs, OpError, OpResult,
    },
    protocol::Op,
};
use crate::native::{
    albums::{
        prose_binding::{
            section_choices, section_heading, ProseBlock, SectionHeading,
            DEFAULT_SECTION_FIELD, STATUS_FIELD,
        },
        prose_contract::{contract_field, ContractField, CONTRACT},
        write::folder_complete,
    },
    projects::wikilink_path_target,
};

/// One usable `prose:` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProseSelection {
    /// Link target, which is what identifies the note.
    pub(crate) target: String,
    /// The link to write when the note changes.
    pub(crate) link: String,
    pub(crate) section_field: String,
    pub(crate) sections: Vec<(String, SectionHeading)>,
}

impl ProseSelection {
    pub(crate) fn from_block(block: &ProseBlock) -> Option<Self> {
        let target = block.note.clone().filter(|_| block.valid)?;
        Some(Self {
            link: format!("[[{target}]]"),
            target,
            section_field: block.section_field.clone(),
            sections: block.sections.clone(),
        })
    }

    /// The same binding, whatever alias or key order spells it.
    pub(crate) fn same_binding(&self, other: &Self) -> bool {
        self.target == other.target
            && self.section_field == other.section_field
            && self.same_sections(&other.sections)
    }

    pub(crate) fn same_sections(
        &self,
        other: &[(String, SectionHeading)],
    ) -> bool {
        let sorted = |sections: &[(String, SectionHeading)]| {
            let mut sections = sections.to_vec();
            sections.sort();
            sections
        };
        sorted(&self.sections) == sorted(other)
    }
}

/// The album's binding as one batch evolves it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ProseState {
    /// The block, when its shape is usable.
    pub(crate) block: Option<ProseSelection>,
    /// The vault accepts the block, so the contract is locked. A held block
    /// locks nothing, because the album then works like an unbound one.
    pub(crate) bound: bool,
    /// A `prose:` key exists, usable or not.
    pub(crate) authored: bool,
}

impl ProseState {
    pub(crate) fn new(block: Option<&ProseBlock>, ready: bool) -> Self {
        Self {
            block: block.and_then(ProseSelection::from_block),
            bound: ready,
            authored: block.is_some(),
        }
    }

    pub(crate) fn binding(&self) -> Option<&ProseSelection> {
        self.block.as_ref().filter(|_| self.bound)
    }

    /// Whether two states mean the same, so a batch between them is a no-op.
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.authored == other.authored
            && self.bound == other.bound
            && match (&self.block, &other.block) {
                (Some(left), Some(right)) => left.same_binding(right),
                (None, None) => true,
                _ => false,
            }
    }
}

/// One contract entry that `prose.set` added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scaffolded {
    pub(crate) field: String,
    /// `None` when the whole field is new.
    pub(crate) choice: Option<String>,
    pub(crate) label: String,
}

impl Scaffolded {
    /// The spelling `restore_absent` uses: `role` or `status.to_write`.
    fn name(&self) -> String {
        match &self.choice {
            Some(choice) => format!("{}.{choice}", self.field),
            None => self.field.clone(),
        }
    }
}

pub(super) fn apply_prose_set(
    op: &Op,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
    walk_by: Option<&str>,
    prose: &mut ProseState,
) -> Result<OpResult, OpError> {
    let Op::ProseSet {
        note,
        section_field,
        sections,
        restore_absent,
    } = op
    else {
        unreachable!("apply_one dispatches only prose.set here");
    };
    let prior = prose.clone();
    let block = match note {
        Some(link) => Some(select(
            link,
            section_field.as_ref(),
            sections.as_deref(),
            index,
            raw,
            prior.block.as_ref(),
        )?),
        None => None,
    };
    let mut scaffolded = Vec::new();
    let mut newly_invalid = 0;
    let mut removed = Vec::new();
    let mut kept = Vec::new();
    match (&block, restore_absent) {
        (_, Some(names)) => {
            if !names.is_empty() && !prior.bound {
                return Err(OpError::invalid(
                    "envelope_wrong_type",
                    index,
                    "restore_absent only undoes a binding, and this album has none",
                ));
            }
            for name in names {
                match remove_scaffolded(name, index, raw, inputs, walk_by)? {
                    Removal::Absent => {}
                    Removal::Removed => removed.push(name.clone()),
                    Removal::Kept(reason) => {
                        kept.push(format!("{name} ({reason})"));
                    }
                }
            }
        }
        (Some(block), None) => {
            (scaffolded, newly_invalid) =
                scaffold(&block.section_field, index, raw, inputs)?;
        }
        (None, None) => {}
    }

    let bound = block.is_some();
    *prose = ProseState {
        block,
        bound,
        authored: bound,
    };

    let mut summary = describe(&prior, prose);
    let added = scaffolded.iter().map(Scaffolded::name).collect::<Vec<_>>();
    for (verb, names) in
        [("adds", &added), ("removes", &removed), ("keeps", &kept)]
    {
        if !names.is_empty() {
            summary.push_str(&format!(" · {verb} {}", names.join(", ")));
        }
    }
    if newly_invalid > 0 {
        summary.push_str(&format!(" · {newly_invalid} newly invalid"));
    }
    // Redoing a bind scaffolds again. Everything else must come back as it
    // was, gaps included.
    let inverse_absent = removed.is_empty().then_some(added);
    Ok(OpResult {
        op_index: index,
        op_name: "prose.set",
        summary,
        derived_key: None,
        filled: None,
        count: None,
        newly_invalid,
        scaffolded,
        inverse: vec![inverse_of(&prior, inverse_absent)],
    })
}

/// The op that returns to `prior`. A held block isn't a binding, so it comes
/// back as an unbind that carries the block's bytes.
fn inverse_of(prior: &ProseState, restore_absent: Option<Vec<String>>) -> Op {
    let Some(block) = prior.binding() else {
        return Op::ProseSet {
            note: None,
            section_field: None,
            sections: None,
            restore_absent,
        };
    };
    Op::ProseSet {
        note: Some(block.link.clone()),
        section_field: Some(Some(block.section_field.clone())),
        sections: Some(
            block
                .sections
                .iter()
                .map(|(choice, heading)| {
                    (choice.clone(), heading.as_str().to_owned())
                })
                .collect(),
        ),
        restore_absent,
    }
}

fn describe(prior: &ProseState, next: &ProseState) -> String {
    match (prior.binding(), next.binding()) {
        (Some(from), Some(to)) if from.same_binding(to) => {
            format!("already bound to [[{}]]", to.target)
        }
        (Some(from), Some(to)) if from.target == to.target => {
            format!("update the binding to [[{}]]", to.target)
        }
        (Some(from), Some(to)) => {
            format!("rebind from [[{}]] to [[{}]]", from.target, to.target)
        }
        (None, Some(to)) => format!("bind to [[{}]]", to.target),
        (Some(from), None) => format!("unbind from [[{}]]", from.target),
        (None, None) if prior.authored => "remove the held prose block".into(),
        (None, None) => "unset prose (already unset)".into(),
    }
}

/// The binding one request asks for, checked against the current schema.
/// `current` supplies whatever the request leaves out.
fn select(
    link: &str,
    section_field: Option<&Option<String>>,
    sections: Option<&[(String, String)]>,
    index: usize,
    raw: &Mapping,
    current: Option<&ProseSelection>,
) -> Result<ProseSelection, OpError> {
    let link = link.trim();
    let target = Some(link)
        .filter(|link| !link.contains(['\n', '\r']))
        .and_then(wikilink_path_target)
        .ok_or_else(|| {
            let mut error = OpError::invalid(
                "album_prose_invalid",
                index,
                format!(
                    "note must be one link, like \"[[your_post]]\"; got {link:?}"
                ),
            );
            error.key_path = Some("prose.note".to_owned());
            error
        })?;

    let name = match (section_field, current) {
        (Some(Some(name)), _) => name.trim().to_owned(),
        (None, Some(current)) => current.section_field.clone(),
        _ => DEFAULT_SECTION_FIELD.to_owned(),
    };
    let declared =
        field_mapping(raw, &name).and_then(|map| field_from_raw(&name, &map));
    let choices =
        section_choices(&name, declared.as_ref()).map_err(|(code, message)| {
            let mut error = OpError::refusal(
                code,
                index,
                message,
                "name the field that holds the note's sections, or add one with field.add",
            );
            error.field = Some(name.clone());
            error.key_path = Some("prose.section_field".to_owned());
            error
        })?;

    let mut exceptions = Vec::new();
    match sections {
        Some(entries) => {
            for (choice, heading) in entries {
                exceptions.push((
                    choice.clone(),
                    exception(&name, choice, heading, &choices, index)?,
                ));
            }
        }
        // Exceptions name choices of one field, so they don't outlive it.
        None => exceptions.extend(
            current
                .filter(|current| current.section_field == name)
                .into_iter()
                .flat_map(|current| current.sections.clone())
                .filter(|(choice, _)| choices.contains(&choice.as_str())),
        ),
    }
    exceptions.sort_by_key(|(choice, _)| {
        choices.iter().position(|key| key == choice)
    });
    Ok(ProseSelection {
        target,
        link: link.to_owned(),
        section_field: name,
        sections: exceptions,
    })
}

fn exception(
    section_field: &str,
    choice: &str,
    heading: &str,
    choices: &[&str],
    index: usize,
) -> Result<SectionHeading, OpError> {
    let refuse = |code, message: String| {
        let mut error = OpError::invalid(code, index, message);
        error.field = Some(section_field.to_owned());
        error.choice = Some(choice.to_owned());
        error.key_path = Some(format!("prose.sections.{choice}"));
        error
    };
    if !choices.contains(&choice) {
        return Err(refuse(
            "album_prose_section_unknown",
            format!("{choice:?} is not a choice of {section_field:?}"),
        ));
    }
    section_heading(&YamlValue::String(heading.to_owned())).ok_or_else(|| {
        refuse(
            "album_prose_invalid",
            format!(
                "the heading for {choice:?} must be `preamble` or the words of one heading"
            ),
        )
    })
}

/// Add what the contract lacks. `status` leads the record; the other fields
/// follow the section field, in contract order.
fn scaffold(
    section_field: &str,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
) -> Result<(Vec<Scaffolded>, usize), OpError> {
    let mut added = Vec::new();
    let mut newly_invalid = 0;
    for (at, wanted) in CONTRACT.iter().enumerate() {
        if let Some(map) = field_mapping(raw, wanted.key) {
            add_missing_choices(wanted, map, index, raw, &mut added)?;
            continue;
        }
        let order = field_order(raw);
        let slot = if wanted.key == STATUS_FIELD {
            0
        } else {
            order
                .iter()
                .rposition(|key| {
                    key == section_field
                        || CONTRACT[1..at]
                            .iter()
                            .any(|earlier| earlier.key == key)
                })
                .map_or(order.len(), |found| found + 1)
        };
        let map = contract_mapping(wanted);
        let before = field_from_raw(wanted.key, &Mapping::new());
        let after = field_from_raw(wanted.key, &map);
        if let (Some(before), Some(after)) = (before, after) {
            newly_invalid += count_newly_invalid(
                inputs.folder,
                &before,
                &after,
                inputs.today,
            );
        }
        let mut fields = order
            .into_iter()
            .filter_map(|key| {
                field_mapping(raw, &key).map(|existing| (key, existing))
            })
            .collect::<Vec<_>>();
        fields.insert(slot, (wanted.key.to_owned(), map));
        write_field_order(raw, &fields, inputs);
        added.push(Scaffolded {
            field: wanted.key.to_owned(),
            choice: None,
            label: wanted.label.to_owned(),
        });
    }
    Ok((added, newly_invalid))
}

/// Complete a field the album already has, or refuse when it holds
/// something else. Each choice goes right after the contract choice before
/// it, which exists by then.
fn add_missing_choices(
    wanted: &ContractField,
    mut map: Mapping,
    index: usize,
    raw: &mut Mapping,
    added: &mut Vec<Scaffolded>,
) -> Result<(), OpError> {
    let list = mapping_bool(&map, "list").unwrap_or(false);
    let kind = field_kind_name(&map);
    if kind != wanted.kind.name() || list {
        let mut error = OpError::refusal(
            "prose_contract_conflict",
            index,
            format!(
                "a prose album needs {:?} as {}, but this album already uses that key for {}{kind}",
                wanted.key,
                wanted.wanted(),
                if list { "a list of " } else { "" },
            ),
            "rename or retype the field in YAML (`y`), then bind again",
        );
        error.field = Some(wanted.key.to_owned());
        error.key_path = Some(format!("record.fields.{}", wanted.key));
        return Err(error);
    }
    let mut previous = None;
    for choice in wanted.kind.choices() {
        if !choice_exists_in_map(&map, choice.key) {
            let slot = previous
                .and_then(|previous| {
                    choice_order(&map).iter().position(|key| key == previous)
                })
                .map_or(0, |found| found + 1);
            let entry =
                choice_yaml(choice.label, None, Some(choice.description));
            insert_choice(&mut map, choice.key, &entry, slot);
            added.push(Scaffolded {
                field: wanted.key.to_owned(),
                choice: Some(choice.key.to_owned()),
                label: choice.label.to_owned(),
            });
        }
        previous = Some(choice.key);
    }
    insert_field_mapping(raw, wanted.key, map);
    Ok(())
}

fn contract_mapping(wanted: &ContractField) -> Mapping {
    let text = |text: &str| YamlValue::String(text.to_owned());
    let mut map = Mapping::new();
    map.insert(text("label"), text(wanted.label));
    if wanted.required {
        map.insert(text("required"), YamlValue::Bool(true));
    }
    map.insert(text("description"), text(wanted.description));
    let choices = wanted.kind.choices();
    if !choices.is_empty() {
        let mut values = Mapping::new();
        for choice in choices {
            values.insert(
                text(choice.key),
                choice_yaml(choice.label, None, Some(choice.description)),
            );
        }
        map.insert(text("values"), YamlValue::Mapping(values));
    } else if wanted.kind.name() != "text" {
        map.insert(text("values"), text(wanted.kind.name()));
    }
    map
}

enum Removal {
    Absent,
    Removed,
    /// Why it stays.
    Kept(String),
}

/// Take back one scaffolded entry, unless something uses it by now.
fn remove_scaffolded(
    name: &str,
    index: usize,
    raw: &mut Mapping,
    inputs: &ApplyInputs<'_>,
    walk_by: Option<&str>,
) -> Result<Removal, OpError> {
    let (field, choice) = match name.split_once('.') {
        Some((field, choice)) => (field, Some(choice)),
        None => (name, None),
    };
    let scaffolds = contract_field(field).is_some_and(|wanted| {
        choice.is_none_or(|choice| {
            wanted
                .kind
                .choices()
                .iter()
                .any(|known| known.key == choice)
        })
    });
    if !scaffolds {
        return Err(OpError::invalid(
            "envelope_wrong_type",
            index,
            format!(
                "restore_absent may only name fields and choices that prose.set adds; got {name:?}"
            ),
        ));
    }
    if !folder_complete(inputs.folder) {
        return Err(OpError::invalid(
            "incomplete_scan",
            index,
            format!(
                "cannot prove {name:?} unused; the folder scan is incomplete"
            ),
        ));
    }
    let Some(mut map) = field_mapping(raw, field) else {
        return Ok(Removal::Absent);
    };
    let used_by = |records: usize| match records {
        0 => None,
        1 => Some("1 record uses it".to_owned()),
        _ => Some(format!("{records} records use it")),
    };
    let Some(choice) = choice else {
        let refs = inputs.index_refs;
        let named_by = [
            ("index_by", refs.index_by.as_deref() == Some(field)),
            (
                "index_group_by",
                refs.index_group_by.as_deref() == Some(field),
            ),
            (
                "index_facets",
                refs.index_facets.iter().any(|facet| facet == field),
            ),
            ("walk_by", walk_by == Some(field)),
        ]
        .into_iter()
        .find_map(|(key, names)| names.then(|| format!("{key} names it")));
        if let Some(reason) =
            used_by(filled_for(inputs.folder, field)).or(named_by)
        {
            return Ok(Removal::Kept(reason));
        }
        remove_field(raw, field);
        return Ok(Removal::Removed);
    };
    if !choice_exists_in_map(&map, choice) {
        return Ok(Removal::Absent);
    }
    let children = choice_children_in_map(&map, choice);
    if let Some(reason) = used_by(count_for(inputs.folder, field, choice))
        .or_else(|| {
            (!children.is_empty())
                .then(|| format!("{} sits under it", children.join(", ")))
        })
    {
        return Ok(Removal::Kept(reason));
    }
    remove_choice(&mut map, choice);
    insert_field_mapping(raw, field, map);
    Ok(Removal::Removed)
}

/// Refuse to remove what the binding stands on: the section field, a
/// contract field, or one of its required choices.
pub(super) fn refuse_locked(
    field: &str,
    choice: Option<&str>,
    index: usize,
    raw: &Mapping,
    prose: &ProseState,
) -> Result<(), OpError> {
    let Some(block) = prose.binding() else {
        return Ok(());
    };
    let Some(map) = field_mapping(raw, field) else {
        return Ok(());
    };
    let contract = contract_field(field);
    let note = &block.target;
    let (message, key_path) = match choice {
        None if field == block.section_field => (
            format!("field {field:?} holds the sections of [[{note}]]"),
            format!("record.fields.{field}"),
        ),
        None if contract.is_some() => (
            format!("field {field:?} belongs to the binding with [[{note}]]"),
            format!("record.fields.{field}"),
        ),
        Some(choice)
            if choice_exists_in_map(&map, choice)
                && contract.is_some_and(|contract| {
                    let required = contract.kind.choices();
                    required.iter().any(|known| known.key == choice)
                }) =>
        {
            (
                format!(
                    "choice {choice:?} on {field:?} belongs to the binding with [[{note}]]"
                ),
                format!("record.fields.{field}.values.{choice}"),
            )
        }
        _ => return Ok(()),
    };
    let mut error = OpError::refusal(
        "prose_contract_locked",
        index,
        message,
        "unbind the album first (prose.set with \"note\": null); its fields and values all stay",
    );
    error.field = Some(field.to_owned());
    error.choice = choice.map(str::to_owned);
    error.key_path = Some(key_path);
    Err(error)
}

/// A removed section choice takes its heading exception with it, so a typed
/// edit never leaves a warning behind.
pub(super) fn drop_exception(
    field: &str,
    choice: &str,
    prose: &mut ProseState,
    result: &mut OpResult,
) {
    let prior = prose.clone();
    let Some(block) = prose
        .block
        .as_mut()
        .filter(|block| prior.bound && block.section_field == field)
    else {
        return;
    };
    let before = block.sections.len();
    block.sections.retain(|(section, _)| section != choice);
    if block.sections.len() < before {
        result.summary.push_str(" · drops its heading exception");
        // After the choice is back, so the exception names something real.
        result.inverse.push(inverse_of(&prior, Some(Vec::new())));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        plan::{plan_update, UpdatePlan, UpdatePlanError},
        protocol::parse_envelope,
        run::restored_op_to_json,
    };
    use crate::native::{
        albums::{registry::AlbumRegistry, report::schema_fingerprint},
        notebooks::snapshot::VaultSnapshot,
    };
    use chrono::NaiveDate;
    use serde_json::{json, Value};
    use std::fs;
    use tempfile::TempDir;

    /// The live pilot's shape: statuses that double as roles, described
    /// choices, a nested and numbered section field, keys after `record:`.
    const PILOT: &str = r#"---
parent: "[[blog]]"
type: "[[album]]"
title: Zettel
summary: Pieces of one post.
index_facets:
  - status
  - claim
record:
  noun: zettel
  label: Zettel
  dated_notes: true
  fields:
    status:
      required: true
      values:
        seed:
          label: 🌱 Seed
          description: Not triaged. # my own words
        anchor:
          label: ⚓ Anchor
          description: Its own beat.
        fold:
          label: 📎 Fold
          description: Inside a host.
        placed:
          label: 📌 Placed
          description: Covered.
        later:
          label: ⏭️ Later
          description: Another post.
        cut:
          label: ✂️ Cut
          description: Dropped.
      description: Triage each seed once.
      numbered: true
    claim:
      required: true
      description: The one sentence.
    section:
      values:
        intro: 🪝 Intro
        parts: 🧩 Parts
        memory:
          label: 🧠 Memory
          parent: parts
        close: 🏁 Conclusion
      required: true
      description: The section it serves.
      numbered: true
walk_by: section
index_group_by: section
---

Words of mine.
"#;

    const BARE: &str = "---\ntype: \"[[album]]\"\nparent: \"[[blog]]\"\nsummary: Pieces.\nrecord:\n  noun: piece\n  fields:\n    claim:\n      description: The point.\n    chapter:\n      description: Where it goes.\n      values:\n        one: One\n        two: Two\n    tags:\n      list: true\n---\n";

    /// Its own status, all in inline YAML, which an added entry can't join.
    const INLINE: &str = "---\ntype: \"[[album]]\"\nparent: \"[[blog]]\"\nsummary: Pieces.\nrecord:\n  noun: piece\n  fields:\n    status: {values: {open: Open, placed: Placed, done: Done}} # mine\n    section: {values: {one: One, two: Two}}\n    role:\n      values: {fold: Tuck}\n---\n";

    const INLINE_RECORD: &str = "---\ntype: \"[[album]]\"\nparent: \"[[blog]]\"\nsummary: Pieces.\nrecord: {noun: piece, fields: {section: {values: {one: One}}}}\nwalk_by: section\n---\n";

    struct Vault(TempDir);

    impl Vault {
        fn new(album: &str) -> Self {
            let vault = Self(tempfile::tempdir().expect("temporary vault"));
            vault.write("blog.md", "---\ntype: \"[[area]]\"\n---\n");
            for note in ["post", "next"] {
                vault.write(
                    &format!("{note}.md"),
                    "---\ntype: \"[[prose]]\"\n---\n\nWords.\n",
                );
            }
            vault.write("z.md", album);
            fs::create_dir_all(vault.0.path().join("z")).expect("records");
            vault
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).expect("folder");
            fs::write(path, text).expect("write note");
        }

        fn record(&self, stem: &str, fields: &str) {
            self.write(
                &format!("z/{stem}.md"),
                &format!("---\nparent: \"[[z]]\"\ntype: \"[[record]]\"\n{fields}---\n"),
            );
        }

        fn album(&self) -> String {
            fs::read_to_string(self.0.path().join("z.md")).expect("album")
        }

        /// Plan one envelope exactly as the command does.
        fn plan(&self, ops: &Value) -> Result<UpdatePlan, UpdatePlanError> {
            let vault = self.0.path();
            let snapshot = VaultSnapshot::load(vault);
            let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
            let album = &registry
                .albums
                .iter()
                .find(|entry| entry.declaration.path == "z.md")
                .expect("album entry")
                .declaration;
            let expect = schema_fingerprint(
                album.record_type.as_ref().expect("schema"),
                album.plural.as_deref(),
                &album.walk_by_selection(),
                &album.tracks,
                album.prose.as_ref(),
            );
            let envelope = parse_envelope(
                &json!({"schema_version": 1, "expect": expect, "ops": ops})
                    .to_string(),
            )
            .expect("envelope");
            let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
            plan_update(vault, &snapshot, &registry, "z", &envelope, today)
        }

        fn apply(&self, ops: Value) -> UpdatePlan {
            let plan = self.plan(&ops).unwrap_or_else(|error| {
                panic!("{ops}: {error} {:?}", error.hint)
            });
            fs::write(self.0.path().join("z.md"), &plan.after).expect("album");
            plan
        }

        fn refuse(&self, ops: Value) -> UpdatePlanError {
            let before = self.album();
            let error = self.plan(&ops).expect_err(&ops.to_string());
            assert_eq!(self.album(), before);
            error
        }

        /// Give the album the generated index its first write adds, so that
        /// undo can return to the same bytes.
        fn settle(&self) -> String {
            let relabel = json!([{"op": "album.set", "set": {"label": "X"}}]);
            let edit = self.apply(relabel);
            self.apply(inverse(&edit));
            self.album()
        }

        /// Findings about the binding, as `bob albums check` sees them.
        fn prose_findings(&self) -> Vec<&'static str> {
            let vault = self.0.path();
            let snapshot = VaultSnapshot::load(vault);
            let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
            let entry = registry
                .albums
                .iter()
                .find(|entry| entry.declaration.path == "z.md")
                .expect("album entry");
            entry
                .findings
                .iter()
                .map(|finding| finding.code)
                .filter(|code| code.starts_with("album_prose_"))
                .collect()
        }
    }

    fn inverse(plan: &UpdatePlan) -> Value {
        let ops = &plan.schema_edit.inverse_ops;
        ops.iter().map(restored_op_to_json).collect()
    }

    fn bind(note: &str) -> Value {
        json!([{"op": "prose.set", "note": format!("[[{note}]]")}])
    }

    fn added(plan: &UpdatePlan) -> Vec<String> {
        let results = plan.op_outcome.per_op.iter();
        results
            .flat_map(|result| &result.scaffolded)
            .map(super::Scaffolded::name)
            .collect()
    }

    fn field_order(plan: &UpdatePlan) -> Vec<&str> {
        let fields = plan.op_outcome.after_type.fields.iter();
        fields.map(|field| field.key.as_str()).collect()
    }

    fn choice_keys<'a>(plan: &'a UpdatePlan, field: &str) -> Vec<&'a str> {
        let outcome = &plan.op_outcome;
        let field = outcome.after_type.field(field).expect("field");
        let crate::native::records::schema::FieldKind::Choices(choices) =
            &field.kind
        else {
            panic!("not choices");
        };
        choices.iter().map(|choice| choice.value.as_str()).collect()
    }

    /// The album text before its generated index, which only a write makes.
    fn authored(text: &str) -> &str {
        text.split_once("\n## Records").map_or(text, |(top, _)| top)
    }

    #[test]
    fn binding_the_pilot_adds_only_what_it_lacks_where_it_belongs() {
        let vault = Vault::new(PILOT);
        let plan = vault.apply(json!([{
            "op": "prose.set",
            "note": "[[post]]",
            "sections": {"intro": "preamble"},
        }]));
        assert_eq!(
            added(&plan),
            ["status.to_write", "role", "host", "placement", "order"]
        );
        assert_eq!(
            field_order(&plan),
            [
                "status",
                "claim",
                "section",
                "role",
                "host",
                "placement",
                "order"
            ]
        );
        assert_eq!(
            choice_keys(&plan, "status"),
            ["seed", "to_write", "anchor", "fold", "placed", "later", "cut"]
        );
        let text = vault.album();
        for kept in [
            "          description: Not triaged. # my own words\n",
            "      description: Triage each seed once.\n      numbered: true\n",
            "index_group_by: section\nprose:\n  note: \"[[post]]\"\n  sections:\n    intro: preamble\n---\n",
            "        to_write:\n          label: ✍️ To write\n          description: Triaged and wanted; its prose isn't in the piece yet.\n        anchor:\n",
            "    host:\n      label: Host\n      description: The anchor, in the same section, whose beat this fold lives in.\n      values: link\n",
        ] {
            assert!(text.contains(kept), "{kept}\n---\n{text}");
        }
        assert_eq!(vault.prose_findings(), Vec::<&str>::new());
        // Saving the same binding again changes nothing.
        assert!(!vault.plan(&bind("post")).expect("same binding").changed);
    }

    #[test]
    fn a_bare_album_gets_the_whole_contract_after_its_section_field() {
        let vault = Vault::new(BARE);
        vault.record("a", "chapter: one\n");
        vault.record("b", "chapter: two\nstatus: placed\n");
        let request = json!([{
            "op": "prose.set", "note": "[[post]]", "section_field": "chapter",
        }]);
        let plan = vault.apply(request);
        assert_eq!(
            added(&plan),
            ["status", "role", "host", "placement", "order"]
        );
        assert_eq!(
            field_order(&plan),
            [
                "status",
                "claim",
                "chapter",
                "role",
                "host",
                "placement",
                "order",
                "tags"
            ]
        );
        assert_eq!(
            choice_keys(&plan, "status"),
            ["seed", "to_write", "placed", "later", "cut"]
        );
        assert!(plan.op_outcome.after_type.field("status").unwrap().required);
        // Record `a` has no status yet, and the preview says so.
        assert_eq!(plan.op_outcome.per_op[0].newly_invalid, 1);
        assert!(plan.op_outcome.consequence.contains("1 newly invalid"));
        assert!(vault.album().contains(
            "prose:\n  note: \"[[post]]\"\n  section_field: chapter\n"
        ));
        assert_eq!(vault.prose_findings(), Vec::<&str>::new());
    }

    #[test]
    fn an_album_with_its_own_choices_keeps_them_and_their_labels() {
        let vault = Vault::new(INLINE);
        let plan = vault.apply(bind("post"));
        assert_eq!(
            choice_keys(&plan, "status"),
            ["seed", "to_write", "open", "placed", "later", "cut", "done"]
        );
        assert_eq!(choice_keys(&plan, "role"), ["anchor", "fold"]);
        assert!(vault.album().contains("fold: Tuck\n"), "{}", vault.album());
        assert_eq!(
            added(&plan),
            [
                "status.seed",
                "status.to_write",
                "status.later",
                "status.cut",
                "role.anchor",
                "host",
                "placement",
                "order"
            ]
        );
    }

    #[test]
    fn undoing_a_bind_restores_every_byte_and_redo_returns() {
        let crlf = INLINE.replace('\n', "\r\n");
        for album in [PILOT, INLINE, INLINE_RECORD, &crlf] {
            let vault = Vault::new(album);
            let start = vault.settle();
            let bound = vault.apply(bind("post"));
            assert_ne!(vault.album(), start);
            let undone = vault.apply(inverse(&bound));
            assert_eq!(vault.album(), start, "undo of\n{album}");
            vault.apply(inverse(&undone));
            assert_eq!(vault.album(), bound.after, "redo of\n{album}");
        }
    }

    #[test]
    fn undo_keeps_what_records_or_the_index_use_by_now() {
        let vault = Vault::new(PILOT);
        let bound = vault.apply(bind("post"));
        vault.record("a", "section: intro\nstatus: to_write\norder: 10\n");
        // Facets are YAML-only and outside the fingerprint.
        let faceted = vault.album().replace(
            "index_facets:\n  - status\n",
            "index_facets:\n  - role\n",
        );
        vault.write("z.md", &faceted);
        let undone = vault.apply(inverse(&bound));
        assert_eq!(
            undone.op_outcome.per_op[0].summary,
            "unbind from [[post]] · removes host, placement · keeps status.to_write (1 record uses it), role (index_facets names it), order (1 record uses it)"
        );
        assert!(!vault.album().contains("prose:"));
        assert_eq!(
            field_order(&undone),
            ["status", "claim", "section", "role", "order"]
        );
        // Redo fills the gaps back in, in contract order.
        vault.apply(inverse(&undone));
        assert_eq!(authored(&vault.album()), authored(&faceted));

        // An inline mapping that keeps one new entry can't go back inline.
        let vault = Vault::new(INLINE);
        let bound = vault.apply(bind("post"));
        vault.record("a", "section: one\nstatus: later\n");
        let undone = vault.apply(inverse(&bound));
        assert_eq!(
            choice_keys(&undone, "status"),
            ["open", "placed", "later", "done"]
        );
        assert_eq!(choice_keys(&undone, "role"), ["fold"]);
    }

    #[test]
    fn rebinding_changes_only_what_the_request_names() {
        let vault = Vault::new(PILOT);
        vault.apply(json!([{
            "op": "prose.set", "note": "[[post|My Post]]",
            "sections": {"close": "So Long", "intro": "preamble"},
        }]));
        let bound = vault.album().replace(
            "    intro: preamble\n",
            "    intro: preamble # no heading there\n",
        );
        vault.write("z.md", &bound);
        assert!(bound.contains("  note: \"[[post|My Post]]\"\n"), "{bound}");

        let moved = vault.apply(bind("next"));
        assert_eq!(
            vault.album(),
            bound.replace("\"[[post|My Post]]\"", "\"[[next]]\"")
        );
        assert_eq!(
            moved.op_outcome.per_op[0].summary,
            "rebind from [[post]] to [[next]]"
        );
        vault.apply(inverse(&moved));
        assert_eq!(vault.album(), bound);

        let edited = vault.apply(json!([{
            "op": "prose.set", "note": "[[post]]",
            "sections": {"intro": "preamble", "memory": "Recall"},
        }]));
        assert_eq!(
            vault.album(),
            bound.replace("    close: So Long\n", "").replace(
                "no heading there\n",
                "no heading there\n    memory: Recall\n"
            )
        );
        vault.apply(inverse(&edited));
        assert_eq!(vault.album(), bound);

        let cleared = vault.apply(json!([{
            "op": "prose.set", "note": "[[post]]", "sections": null,
        }]));
        assert!(!vault.album().contains("  sections:"));
        vault.apply(inverse(&cleared));
        assert_eq!(vault.album(), bound);

        // An exception names a choice of one field, so it goes with it.
        let field = json!([
            {"op": "field.add", "label": "Act", "kind": "choices",
             "description": "Act.",
             "choices": [{"label": "One", "description": "First."}]},
            {"op": "prose.set", "note": "[[post]]", "section_field": "act"},
        ]);
        let moved = vault.apply(field);
        let text = vault.album();
        assert!(text.contains("  section_field: act\n"), "{text}");
        assert!(!text.contains("  sections:"), "{text}");
        let back = json!([{
            "op": "prose.set", "note": "[[post]]", "section_field": null,
        }]);
        assert!(!vault.plan(&back).unwrap().after.contains("section_field"));
        vault.apply(inverse(&moved));
        assert_eq!(vault.album(), bound);
    }

    #[test]
    fn unbinding_keeps_all_data_and_undo_puts_the_block_back_in_place() {
        // A hand-written binding, mid-file and short of the contract.
        let authored = PILOT.replace(
            "record:\n",
            "prose: # feeds the post\n  sections: {intro: preamble}\n  note: '[[post]]'\nrecord:\n",
        );
        let vault = Vault::new(&authored);
        let unbind = json!([{"op": "prose.set", "note": null}]);
        let plan = vault.apply(unbind.clone());
        assert_eq!(added(&plan), Vec::<String>::new());
        assert!(vault.album().starts_with(PILOT.trim_end_matches('\n')));
        vault.apply(inverse(&plan));
        // Undo adds nothing, though the contract still has gaps.
        assert!(vault.album().starts_with(authored.trim_end_matches('\n')));
        assert!(!vault.plan(&unbind).unwrap().after.contains("prose:"));
        // Binding again is how the gaps get filled.
        assert_eq!(vault.prose_findings(), ["album_prose_contract_incomplete"]);
        assert_eq!(added(&vault.apply(bind("post"))).len(), 5);
        assert_eq!(vault.prose_findings(), Vec::<&str>::new());
        vault.apply(json!([
            {"op": "prose.set", "note": null},
            {"op": "field.remove", "field": "host"},
        ]));
    }

    #[test]
    fn a_held_block_can_be_replaced_and_comes_back_as_it_was() {
        for block in [
            "prose:\n  note: \"[[gone]]\" # soon\n",
            "prose: \"[[post]]\"\n",
            "prose:\n  note: \"[[blog]]\"\n  section_field: claim\n",
        ] {
            let held = PILOT.replace("record:\n", &format!("{block}record:\n"));
            let vault = Vault::new(&held);
            assert!(!vault.prose_findings().is_empty());
            // A held binding locks nothing.
            vault
                .plan(&json!([
                    {"op": "choice.remove", "field": "status", "value": "cut"},
                ]))
                .expect("not locked");
            let plan = vault.apply(json!([{
                "op": "prose.set", "note": "[[post]]", "section_field": null,
            }]));
            assert_eq!(vault.prose_findings(), Vec::<&str>::new(), "{block}");
            vault.apply(inverse(&plan));
            assert!(
                vault.album().starts_with(held.trim_end_matches('\n')),
                "{}",
                vault.album()
            );
            vault.apply(json!([{"op": "prose.set", "note": null}]));
            assert!(!vault.album().contains("prose:"));
        }

        // Asking for the binding that is already held is not a success.
        let held = PILOT
            .replace("record:\n", "prose:\n  note: \"[[gone]]\"\nrecord:\n");
        let vault = Vault::new(&held);
        assert_eq!(vault.refuse(bind("gone")).code, "album_prose_note_missing");
        // Undo must not bring back a block that started working meanwhile.
        let plan = vault.apply(bind("post"));
        vault.write("gone.md", "---\ntype: \"[[prose]]\"\n---\n");
        assert_eq!(vault.refuse(inverse(&plan)).code, "schema_restore_stale");
    }

    #[test]
    fn a_note_must_be_free_prose() {
        let vault = Vault::new(PILOT);
        for (note, code) in [
            ("[[gone]]", "album_prose_note_missing"),
            ("[[blog]]", "album_prose_note_not_prose"),
            ("post", "album_prose_invalid"),
            ("[[post]]\n[[next]]", "album_prose_invalid"),
        ] {
            let error =
                vault.refuse(json!([{"op": "prose.set", "note": note}]));
            assert_eq!(error.code, code, "{note}");
            assert_eq!(error.op_index, Some(0), "{note}");
            assert_eq!(error.key_path.as_deref(), Some("prose.note"));
        }

        let bound = vault.apply(bind("post"));
        let unbound = vault.apply(json!([{"op": "prose.set", "note": null}]));
        drop(bound);
        let other = BARE.replace("noun: piece", "noun: scrap").replace(
            "record:",
            "prose: {note: \"[[post]]\", section_field: chapter}\nrecord:",
        );
        vault.write("y.md", &other);
        for ops in [bind("post"), inverse(&unbound)] {
            let error = vault.refuse(ops);
            assert_eq!(error.code, "album_prose_note_duplicate");
            assert_eq!(
                error.message,
                "post.md already gets its beats from y.md; a prose note has one album"
            );
            assert!(error.hint.unwrap().contains("unbind y.md first"));
        }
        vault.apply(bind("next"));
    }

    #[test]
    fn a_request_the_schema_cannot_carry_is_refused() {
        let vault = Vault::new(PILOT);
        let request = |extra: Value| {
            let mut op = json!({"op": "prose.set", "note": "[[post]]"});
            op.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            json!([op])
        };
        for (extra, code, key_path) in [
            (
                json!({"section_field": "chapter"}),
                "album_prose_section_field_unknown",
                "prose.section_field",
            ),
            (
                json!({"section_field": "claim"}),
                "album_prose_section_field_not_choices",
                "prose.section_field",
            ),
            (
                json!({"section_field": "status"}),
                "album_prose_section_field_not_choices",
                "prose.section_field",
            ),
            (
                json!({"sections": {"gone": "preamble"}}),
                "album_prose_section_unknown",
                "prose.sections.gone",
            ),
            (
                json!({"sections": {"intro": "🎉"}}),
                "album_prose_invalid",
                "prose.sections.intro",
            ),
        ] {
            let error = vault.refuse(request(extra));
            assert_eq!(error.code, code);
            assert_eq!(error.key_path.as_deref(), Some(key_path));
        }
        // Nothing to fill in, and nothing to take back.
        assert_eq!(
            vault
                .refuse(json!([{
                    "op": "prose.set", "note": null, "restore_absent": ["claim"],
                }]))
                .code,
            "envelope_wrong_type"
        );
        vault.apply(bind("post"));
        assert_eq!(
            vault
                .refuse(json!([{
                    "op": "prose.set", "note": null, "restore_absent": ["claim"],
                }]))
                .code,
            "envelope_wrong_type"
        );

        for (field, message) in [
            ("host: {}", "this album already uses that key for text"),
            ("order: {list: true, values: number}", "a list of number"),
            ("status: {values: date}", "already uses that key for date"),
        ] {
            let vault = Vault::new(
                &BARE.replace("claim:\n      description: The point.", field),
            );
            let error = vault.refuse(json!([{
                "op": "prose.set", "note": "[[post]]", "section_field": "chapter",
            }]));
            assert_eq!(error.code, "prose_contract_conflict");
            assert!(error.message.contains(message), "{}", error.message);
            assert_eq!(
                error.field.as_deref(),
                field.split_once(':').map(|(key, _)| key)
            );
        }
    }

    #[test]
    fn the_contract_is_locked_exactly_while_bound() {
        let vault = Vault::new(PILOT);
        vault.apply(bind("post"));
        let field = |key: &str| json!({"op": "field.remove", "field": key});
        let choice = |key: &str, value: &str| json!({"op": "choice.remove", "field": key, "value": value});
        let mut locked = vec![field("section")];
        for wanted in super::CONTRACT {
            locked.push(field(wanted.key));
            locked.extend(
                wanted
                    .kind
                    .choices()
                    .iter()
                    .map(|c| choice(wanted.key, c.key)),
            );
        }
        assert_eq!(locked.len(), 13);
        for op in locked {
            let error = vault.refuse(json!([op]));
            assert_eq!(error.code, "prose_contract_locked", "{op}");
            assert!(error.message.contains("[[post]]"), "{}", error.message);
            assert_eq!(error.field.as_deref(), op["field"].as_str());
            assert_eq!(error.choice.as_deref(), op["value"].as_str());
            // In one batch, the lock starts and ends with the binding.
            let unbind = json!({"op": "prose.set", "note": null});
            let error = vault.refuse(json!([unbind, bind("post")[0], op]));
            assert_eq!(error.code, "prose_contract_locked", "{op}");
        }
        // Words stay editable, and so does everything outside the contract.
        vault.apply(json!([
            {"op": "field.set", "field": "role", "set": {"label": "Part"}},
            {"op": "choice.set", "field": "status", "value": "cut",
             "set": {"label": "Gone", "description": "No."}},
            choice("status", "anchor"),
            choice("status", "fold"),
            {"op": "prose.set", "note": null},
            field("role"),
            choice("status", "to_write"),
        ]));
    }

    #[test]
    fn removing_a_section_choice_takes_its_exception_along() {
        let vault = Vault::new(PILOT);
        vault.apply(json!([{
            "op": "prose.set", "note": "[[post]]",
            "sections": {"intro": "preamble", "close": "So Long"},
        }]));
        let bound = vault.album();
        for (value, left) in [
            ("close", "  sections:\n    intro: preamble\n---\n"),
            ("intro", "  note: \"[[post]]\"\n---\n"),
        ] {
            vault.apply(json!([
                {"op": "choice.remove", "field": "section", "value": value},
            ]));
            assert!(vault.album().contains(left), "{}", vault.album());
            assert_eq!(vault.prose_findings(), Vec::<&str>::new());
        }
        vault.write("z.md", &bound);
        let plan = vault.apply(json!([
            {"op": "choice.remove", "field": "section", "value": "close"},
        ]));
        vault.apply(inverse(&plan));
        assert_eq!(vault.album(), bound);
    }

    #[test]
    fn a_mixed_batch_undoes_to_its_first_byte() {
        for album in [PILOT, INLINE] {
            let vault = Vault::new(album);
            let start = vault.settle();
            let section = if album == PILOT { "parts" } else { "two" };
            let plan = vault.apply(json!([
                {"op": "prose.set", "note": "[[post]]"},
                {"op": "choice.set", "field": "status", "value": "seed",
                 "set": {"description": "Mine."}},
                {"op": "choice.add", "field": "status", "label": "Asleep",
                 "description": "Waiting.", "position": 0},
                {"op": "field.set", "field": "role",
                 "set": {"description": "Which?"}},
                {"op": "prose.set", "note": "[[next]]",
                 "sections": {section: "Middle"}},
            ]));
            vault.apply(inverse(&plan));
            assert_eq!(vault.album(), start, "{album}");
        }
    }

    #[test]
    fn restore_bytes_cannot_smuggle_in_another_edit() {
        let vault = Vault::new(PILOT);
        let bound = vault.apply(bind("post"));
        let mut undo = inverse(&bound);
        let span = undo[0]["restore"]["spans"][0].clone();
        for (key_path, prior) in [
            ("record.noun", json!("  noun: x\n")),
            ("walk_by", json!("walk_by: status\n")),
        ] {
            let mut forged = undo.clone();
            forged[0]["restore"]["spans"][0]["key_path"] = json!(key_path);
            forged[0]["restore"]["spans"][0]["prior"] = prior;
            let envelope = json!({
                "schema_version": 1, "expect": "sha256:0", "ops": forged,
            });
            if parse_envelope(&envelope.to_string()).is_ok() {
                assert_eq!(
                    vault.refuse(forged).code,
                    "schema_restore_invalid",
                    "{key_path}"
                );
            }
        }
        // A prior block must be one `prose:` entry.
        undo[0]["restore"]["spans"][0] = span;
        undo[0]["restore"]["spans"][0]["prior"] =
            json!("prose:\n  note: x\nwalk_by: status\n");
        assert_eq!(vault.refuse(undo).code, "schema_restore_invalid");
    }
}
