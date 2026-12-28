use std::{collections::BTreeSet, path::Path};

use serde_yaml::Value;

use super::{ConfigError, RawConfig};
use crate::native::{
    relation_labels::relation_label_key,
    task_relations::label::normalize_relation_label,
};

/// The config key of the labels that hold an agent.
pub(crate) const AGENT_WAIT_LIST: &str = "agent_wait_labels";
pub(crate) const CLOSE_AFTER_LIST: &str = "close_after_labels";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CancelLabel {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) dependents: DependentsPolicy,
}

pub(crate) type CompleteLabel = CancelLabel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DependentsPolicy {
    Free,
    Move,
}

impl DependentsPolicy {
    #[cfg(test)]
    fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Move => "move",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseEffect {
    Cancel,
    Complete,
    Merge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LabelEffect {
    Cancel,
    Complete,
    Merge,
    Successor,
    CloseAfter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelationsConfig {
    pub(crate) linked_from_lines: bool,
    pub(crate) linked_from_mentions: bool,
    pub(crate) cancel_labels: Vec<CancelLabel>,
    pub(crate) complete_labels: Vec<CompleteLabel>,
    pub(crate) merge_labels: Vec<CancelLabel>,
    pub(crate) successor_labels: Vec<CancelLabel>,
    /// Finish the source when its targets are done, never on adding the link.
    pub(crate) close_after_labels: Vec<CancelLabel>,
    /// Labels that hold their source's agent until the target's work lands
    /// (`docs/task-relations.md` §24). May overlap `successor_labels`.
    pub(crate) agent_wait_labels: Vec<CancelLabel>,
    /// The first problem in `agent_wait_labels`. A list that lost an entry
    /// would launch an agent early, so whoever launches must stop instead.
    pub(crate) agent_wait_error: Option<String>,
    pub(crate) warnings: Vec<String>,
}

impl Default for RelationsConfig {
    fn default() -> Self {
        Self {
            linked_from_lines: true,
            linked_from_mentions: true,
            cancel_labels: Vec::new(),
            complete_labels: Vec::new(),
            merge_labels: Vec::new(),
            successor_labels: Vec::new(),
            close_after_labels: Vec::new(),
            agent_wait_labels: Vec::new(),
            agent_wait_error: None,
            warnings: Vec::new(),
        }
    }
}

impl RelationsConfig {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_cancel_label(&self, key: &str) -> bool {
        self.cancel_labels.iter().any(|label| label.key == key)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_complete_label(&self, key: &str) -> bool {
        self.complete_labels.iter().any(|label| label.key == key)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_merge_label(&self, key: &str) -> bool {
        self.merge_labels.iter().any(|label| label.key == key)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_successor_label(&self, key: &str) -> bool {
        self.successor_labels.iter().any(|label| label.key == key)
    }

    pub(crate) fn is_close_after_label(&self, key: &str) -> bool {
        self.close_after_labels.iter().any(|label| label.key == key)
    }

    /// Whether the label holds its source's agent.
    pub(crate) fn is_agent_wait_label(&self, key: &str) -> bool {
        self.agent_wait_labels.iter().any(|label| label.key == key)
    }

    /// Whether the config gives the label any meaning beyond its words.
    pub(crate) fn has_effect(&self, key: &str) -> bool {
        self.label_effect(key).is_some() || self.is_agent_wait_label(key)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn label_effect(&self, key: &str) -> Option<LabelEffect> {
        if self.is_cancel_label(key) {
            Some(LabelEffect::Cancel)
        } else if self.is_complete_label(key) {
            Some(LabelEffect::Complete)
        } else if self.is_merge_label(key) {
            Some(LabelEffect::Merge)
        } else if self.is_successor_label(key) {
            Some(LabelEffect::Successor)
        } else if self.is_close_after_label(key) {
            Some(LabelEffect::CloseAfter)
        } else {
            None
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn close_effect(&self, key: &str) -> Option<CloseEffect> {
        match self.label_effect(key) {
            Some(LabelEffect::Cancel) => Some(CloseEffect::Cancel),
            Some(LabelEffect::Complete) => Some(CloseEffect::Complete),
            Some(LabelEffect::Merge) => Some(CloseEffect::Merge),
            Some(LabelEffect::Successor | LabelEffect::CloseAfter) | None => {
                None
            }
        }
    }

    /// Every configured effect label in list order: cancel, complete,
    /// merge, successor, close after, then agent wait. A label that both
    /// offers its source and holds its agent comes twice.
    pub(crate) fn effect_labels(&self) -> impl Iterator<Item = &CancelLabel> {
        self.cancel_labels
            .iter()
            .chain(&self.complete_labels)
            .chain(&self.merge_labels)
            .chain(&self.successor_labels)
            .chain(&self.close_after_labels)
            .chain(&self.agent_wait_labels)
    }

    pub(crate) fn dependents_policy(
        &self,
        key: &str,
    ) -> Option<DependentsPolicy> {
        self.cancel_labels
            .iter()
            .chain(self.complete_labels.iter())
            .find(|label| label.key == key)
            .map(|label| label.dependents)
            .or_else(|| {
                self.is_merge_label(key).then_some(DependentsPolicy::Move)
            })
    }

    pub(crate) fn moves_dependents(&self, key: &str) -> bool {
        matches!(
            self.close_effect(key),
            Some(CloseEffect::Cancel | CloseEffect::Complete)
        ) && self.dependents_policy(key) == Some(DependentsPolicy::Move)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn cancel_label_for_inverse(&self, key: &str) -> Option<&str> {
        self.close_label_for_inverse(key)
            .filter(|(_, effect)| *effect == CloseEffect::Cancel)
            .map(|(label, _)| label)
    }

    pub(crate) fn close_label_for_inverse(
        &self,
        key: &str,
    ) -> Option<(&str, CloseEffect)> {
        self.label_for_inverse(key)
            .and_then(|(label, effect)| match effect {
                LabelEffect::Cancel => Some((label, CloseEffect::Cancel)),
                LabelEffect::Complete => Some((label, CloseEffect::Complete)),
                LabelEffect::Merge => Some((label, CloseEffect::Merge)),
                LabelEffect::Successor | LabelEffect::CloseAfter => None,
            })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn label_for_inverse(
        &self,
        key: &str,
    ) -> Option<(&str, LabelEffect)> {
        self.cancel_labels
            .iter()
            .map(|label| (label, LabelEffect::Cancel))
            .chain(
                self.complete_labels
                    .iter()
                    .map(|label| (label, LabelEffect::Complete)),
            )
            .chain(
                self.successor_labels
                    .iter()
                    .map(|label| (label, LabelEffect::Successor)),
            )
            .chain(
                self.merge_labels
                    .iter()
                    .map(|label| (label, LabelEffect::Merge)),
            )
            .chain(
                self.close_after_labels
                    .iter()
                    .map(|label| (label, LabelEffect::CloseAfter)),
            )
            .find_map(|(label, effect)| {
                crate::native::task_relations::label::inverse_phrase(
                    &label.name,
                )
                .filter(|inverse| relation_label_key(inverse) == key)
                .map(|_| (label.name.as_str(), effect))
            })
    }
}

/// Merge-hold label keys: every configured `relations.merge_labels` key
/// plus the default `merged into` fallback the merge writer uses when no
/// custom label is supplied.
pub(crate) fn merge_hold_keys(relations: &RelationsConfig) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for label in &relations.merge_labels {
        keys.insert(label.key.clone());
    }
    keys.insert(relation_label_key("merged into"));
    keys
}

pub(crate) fn load_relations_config(
    path: &Path,
) -> Result<RelationsConfig, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RelationsConfig::default());
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_relations_config(&text, path)
}

pub(crate) fn parse_relations_config(
    text: &str,
    path: &Path,
) -> Result<RelationsConfig, ConfigError> {
    let config: RawConfig = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;
    let Some(relations) = config.relations else {
        return Ok(RelationsConfig::default());
    };
    if relations.is_null() {
        return Ok(RelationsConfig::default());
    }
    let path_display = path.display();
    let Some(mapping) = relations.as_mapping() else {
        return Err(ConfigError::Invalid(format!(
            "relations in {path_display} must be a mapping"
        )));
    };
    let key = Value::String("linked_from_lines".to_string());
    let mentions_key = Value::String("linked_from_mentions".to_string());
    let cancel_key = Value::String("cancel_labels".to_string());
    let complete_key = Value::String("complete_labels".to_string());
    let merge_key = Value::String("merge_labels".to_string());
    let successor_key = Value::String("successor_labels".to_string());
    let agent_wait_key = Value::String(AGENT_WAIT_LIST.to_string());
    let mut warnings = Vec::new();
    let linked_from_lines = match mapping.get(&key) {
        None | Some(Value::Null) => true,
        Some(Value::Bool(value)) => *value,
        Some(value) => {
            warnings.push(format!(
                "relations.linked_from_lines in {path_display} must be a boolean; got {}; using relations.linked_from_lines=true",
                yaml_type(value)
            ));
            true
        }
    };
    let linked_from_mentions = match mapping.get(&mentions_key) {
        None | Some(Value::Null) => true,
        Some(Value::Bool(value)) => *value,
        Some(value) => {
            warnings.push(format!(
                "relations.linked_from_mentions in {path_display} must be a boolean; got {}; using relations.linked_from_mentions=true",
                yaml_type(value)
            ));
            true
        }
    };
    let mut cancel_labels = parse_effect_labels(
        mapping.get(&cancel_key),
        &path_display.to_string(),
        "cancel_labels",
        "cancelling",
        true,
        &mut warnings,
    );
    let mut complete_labels = parse_effect_labels(
        mapping.get(&complete_key),
        &path_display.to_string(),
        "complete_labels",
        "completing",
        true,
        &mut warnings,
    );
    let mut merge_labels = parse_effect_labels(
        mapping.get(&merge_key),
        &path_display.to_string(),
        "merge_labels",
        "merging nothing",
        false,
        &mut warnings,
    );
    let mut successor_labels = parse_effect_labels(
        mapping.get(&successor_key),
        &path_display.to_string(),
        "successor_labels",
        "offering successors",
        false,
        &mut warnings,
    );
    let mut close_after_labels = parse_effect_labels(
        mapping.get(CLOSE_AFTER_LIST),
        &path_display.to_string(),
        CLOSE_AFTER_LIST,
        "closing",
        false,
        &mut warnings,
    );
    let mut wait_warnings = Vec::new();
    let mut agent_wait_labels = parse_effect_labels(
        mapping.get(&agent_wait_key),
        &path_display.to_string(),
        AGENT_WAIT_LIST,
        "holding",
        false,
        &mut wait_warnings,
    );
    let entries = |labels: &[CancelLabel]| {
        labels
            .iter()
            .map(|label| (label.key.clone(), label.name.clone()))
            .collect()
    };
    let (overlap_keys, skipped_after, mut overlap_warnings) =
        crate::native::task_merge::overlapping_effect_keys(
            &path_display.to_string(),
            &[
                ("cancel_labels", entries(&cancel_labels)),
                ("complete_labels", entries(&complete_labels)),
                ("successor_labels", entries(&successor_labels)),
                ("merge_labels", entries(&merge_labels)),
                (AGENT_WAIT_LIST, entries(&agent_wait_labels)),
                (CLOSE_AFTER_LIST, entries(&close_after_labels)),
            ],
        );
    close_after_labels.retain(|label| !skipped_after.contains(&label.key));
    let agent_wait_error = wait_warnings
        .iter()
        .chain(&overlap_warnings)
        .find(|warning| warning.contains(AGENT_WAIT_LIST))
        // Every warning ends in what the other commands do about it.
        .map(|warning| {
            warning.rsplit_once("; ").map_or(&**warning, |(why, _)| why)
        })
        .map(str::to_owned);
    warnings.append(&mut wait_warnings);
    // The helper visits keys in first-use order across the lists, which
    // matches the legacy iteration sequence.
    warnings.append(&mut overlap_warnings);
    if !overlap_keys.is_empty() {
        cancel_labels.retain(|label| !overlap_keys.contains(&label.key));
        complete_labels.retain(|label| !overlap_keys.contains(&label.key));
        merge_labels.retain(|label| !overlap_keys.contains(&label.key));
        successor_labels.retain(|label| !overlap_keys.contains(&label.key));
        agent_wait_labels.retain(|label| !overlap_keys.contains(&label.key));
    }
    Ok(RelationsConfig {
        linked_from_lines,
        linked_from_mentions,
        cancel_labels,
        complete_labels,
        merge_labels,
        successor_labels,
        close_after_labels,
        agent_wait_labels,
        agent_wait_error,
        warnings,
    })
}

fn parse_effect_labels(
    value: Option<&Value>,
    path: &str,
    field: &str,
    verb: &str,
    allow_dependents: bool,
    warnings: &mut Vec<String>,
) -> Vec<CancelLabel> {
    let Some(value) = value else {
        return Vec::new();
    };
    if value.is_null() {
        return Vec::new();
    }
    let Some(entries) = value.as_sequence() else {
        warnings.push(format!(
            "invalid relations.{field} in {path}: expected a list of relation labels; {verb} nothing"
        ));
        return Vec::new();
    };

    let mut labels = Vec::new();
    let mut seen = std::collections::BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let (raw, dependents) = match parse_effect_label_entry(
            entry,
            allow_dependents,
        ) {
            Ok(parsed) => parsed,
            Err(reason) => {
                warnings.push(format!(
                    "invalid relations.{field} entry {} in {path}: {reason}; skipping",
                    index + 1
                ));
                continue;
            }
        };
        let name = match normalize_relation_label(raw) {
            Ok(name) => name,
            Err(error) => {
                let reason = if error
                    == crate::native::task_relations::label::LabelError::ReservedMention
                {
                    "💬 is reserved for text mentions".to_string()
                } else {
                    format!("{error:?}")
                };
                warnings.push(format!(
                    "invalid relations.{field} entry {} in {path}: {reason}; skipping",
                    index + 1
                ));
                continue;
            }
        };
        let key = relation_label_key(&name);
        if crate::native::task_relations::is_chain_label(&key) {
            warnings.push(format!(
                "invalid relations.{field} entry {} in {path}: {name:?} is reserved for recurring task chains; skipping",
                index + 1
            ));
            continue;
        }
        if let Some(previous) = seen.get(&key) {
            if *previous != dependents {
                warnings.push(format!(
                    "duplicate relations.{field} entry {} in {path}: conflicting dependents policy for {name:?}; keeping the first",
                    index + 1
                ));
            }
            continue;
        }
        seen.insert(key.clone(), dependents);
        labels.push(CancelLabel {
            key,
            name,
            dependents,
        });
    }
    labels
}

fn parse_effect_label_entry(
    entry: &Value,
    allow_dependents: bool,
) -> Result<(&str, DependentsPolicy), String> {
    match entry {
        Value::String(label) => Ok((label, DependentsPolicy::Free)),
        Value::Mapping(mapping) => {
            let label_key = Value::String("label".to_string());
            let dependents_key = Value::String("dependents".to_string());
            for key in mapping.keys() {
                let Some(name) = key.as_str() else {
                    return Err(format!(
                        "mapping keys must be strings (got {})",
                        yaml_type(key)
                    ));
                };
                if name == "label" {
                    continue;
                }
                if name == "dependents" && allow_dependents {
                    continue;
                }
                if name == "dependents" {
                    return Err(
                        "`dependents` is not allowed in this list".into()
                    );
                }
                return Err(format!("unknown mapping key {name:?}"));
            }
            let Some(label) = mapping.get(&label_key) else {
                return Err("missing required `label`".into());
            };
            let Some(label) = label.as_str() else {
                return Err(format!(
                    "`label` must be a string (got {})",
                    yaml_type(label)
                ));
            };
            let dependents = match mapping.get(&dependents_key) {
                None => DependentsPolicy::Free,
                Some(Value::String(value)) if value == "free" => {
                    DependentsPolicy::Free
                }
                Some(Value::String(value)) if value == "move" => {
                    DependentsPolicy::Move
                }
                Some(value) => {
                    return Err(format!(
                        "`dependents` must be exactly `free` or `move` (got {})",
                        yaml_type(value)
                    ));
                }
            };
            Ok((label, dependents))
        }
        other => Err(format!(
            "expected a string or mapping with `label` (got {})",
            yaml_type(other)
        )),
    }
}

fn yaml_type(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => format!("{value:?}"),
        Value::Sequence(_) => "sequence".to_string(),
        Value::Mapping(_) => "mapping".to_string(),
        Value::Tagged(_) => "tagged value".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEPENDENT_MOVE_VECTORS: &str =
        include_str!("../../../tests/fixtures/dependent_moves/vectors.json");

    fn labels_with_dependents(
        labels: &[CancelLabel],
    ) -> Vec<serde_json::Value> {
        labels
            .iter()
            .map(|label| {
                serde_json::json!({
                    "label": label.name,
                    "dependents": label.dependents.as_str(),
                })
            })
            .collect()
    }

    fn labels_without_dependents(
        labels: &[CancelLabel],
    ) -> Vec<serde_json::Value> {
        labels
            .iter()
            .map(|label| serde_json::json!({ "label": label.name }))
            .collect()
    }

    #[test]
    fn dependent_move_config_vectors() {
        let vectors: serde_json::Value =
            serde_json::from_str(DEPENDENT_MOVE_VECTORS)
                .expect("dependent_moves vectors parse");
        for vector in vectors["config"].as_array().expect("config vectors") {
            let id = vector["id"].as_str().expect("vector id");
            let yaml = vector["yaml"].as_str().expect("vector yaml");
            let expected = &vector["expected"];
            let parsed = parse_relations_config(yaml, Path::new("/config.yml"))
                .unwrap_or_else(|error| panic!("{id}: {error}"));
            let actual = serde_json::json!({
                "cancel": labels_with_dependents(&parsed.cancel_labels),
                "complete": labels_with_dependents(&parsed.complete_labels),
                "successor": labels_without_dependents(&parsed.successor_labels),
                "merge": labels_without_dependents(&parsed.merge_labels),
                "warning_count": parsed.warnings.len(),
            });
            assert_eq!(actual, *expected, "{id}: {}", vector["name"]);

            for label in
                parsed.cancel_labels.iter().chain(&parsed.complete_labels)
            {
                assert_eq!(
                    parsed.dependents_policy(&label.key),
                    Some(label.dependents),
                    "{id}: configured close policy for {}",
                    label.name
                );
                assert_eq!(
                    parsed.moves_dependents(&label.key),
                    label.dependents == DependentsPolicy::Move,
                    "{id}: close move flag for {}",
                    label.name
                );
            }
            for label in &parsed.merge_labels {
                assert_eq!(
                    parsed.dependents_policy(&label.key),
                    Some(DependentsPolicy::Move),
                    "{id}: merge labels always move dependents"
                );
                assert!(
                    !parsed.moves_dependents(&label.key),
                    "{id}: moves_dependents is only for cancel/complete labels"
                );
            }
        }
    }

    #[test]
    fn linked_from_lines_defaults_true_and_parses_false() {
        let defaulted = parse_relations_config(
            "properties: []\n",
            Path::new("/config.yml"),
        )
        .expect("absent relations block");
        assert!(defaulted.linked_from_lines);

        let null_block =
            parse_relations_config("relations:\n", Path::new("/config.yml"))
                .expect("null relations block");
        assert!(null_block.linked_from_lines);

        let null_value = parse_relations_config(
            "relations:\n  linked_from_lines: null\n",
            Path::new("/config.yml"),
        )
        .expect("null key falls back to default");
        assert!(null_value.linked_from_lines);

        let enabled = parse_relations_config(
            "relations:\n  linked_from_lines: true\n",
            Path::new("/config.yml"),
        )
        .expect("explicit true");
        assert!(enabled.linked_from_lines);

        let disabled = parse_relations_config(
            "relations:\n  linked_from_lines: false\n",
            Path::new("/config.yml"),
        )
        .expect("explicit false");
        assert!(!disabled.linked_from_lines);
        assert!(disabled.linked_from_mentions);
    }

    #[test]
    fn linked_from_mentions_defaults_true_and_parses_false() {
        let defaulted = parse_relations_config(
            "properties: []\n",
            Path::new("/config.yml"),
        )
        .expect("absent relations block");
        assert!(defaulted.linked_from_mentions);

        let null_value = parse_relations_config(
            "relations:\n  linked_from_mentions: null\n",
            Path::new("/config.yml"),
        )
        .expect("null key falls back to default");
        assert!(null_value.linked_from_mentions);

        let enabled = parse_relations_config(
            "relations:\n  linked_from_mentions: true\n",
            Path::new("/config.yml"),
        )
        .expect("explicit true");
        assert!(enabled.linked_from_mentions);

        let disabled = parse_relations_config(
            "relations:\n  linked_from_mentions: false\n",
            Path::new("/config.yml"),
        )
        .expect("explicit false");
        assert!(!disabled.linked_from_mentions);
    }

    #[test]
    fn whole_relations_section_still_requires_a_mapping() {
        assert!(matches!(
            parse_relations_config(
                "relations: [true]\n",
                Path::new("/config.yml")
            ),
            Err(ConfigError::Invalid(_))
        ));
    }

    #[test]
    fn reports_invalid_linked_from_lines_path_and_type() {
        let parsed = parse_relations_config(
            "relations:\n  linked_from_lines: 1\n",
            Path::new("/tmp/bob-config.yml"),
        )
        .expect("invalid mirror flag uses conservative default");
        assert!(parsed.linked_from_lines);
        assert_eq!(
            parsed.warnings,
            ["relations.linked_from_lines in /tmp/bob-config.yml must be a boolean; got 1; using relations.linked_from_lines=true"]
        );
    }

    #[test]
    fn reports_invalid_linked_from_mentions_path_and_type() {
        let parsed = parse_relations_config(
            "relations:\n  linked_from_mentions: 1\n",
            Path::new("/tmp/bob-config.yml"),
        )
        .expect("invalid mention flag uses conservative default");
        assert!(parsed.linked_from_mentions);
        assert_eq!(
            parsed.warnings,
            ["relations.linked_from_mentions in /tmp/bob-config.yml must be a boolean; got 1; using relations.linked_from_mentions=true"]
        );
    }

    #[test]
    fn recurring_chain_labels_never_trigger_effects() {
        for field in [
            "cancel_labels",
            "complete_labels",
            "merge_labels",
            "successor_labels",
            CLOSE_AFTER_LIST,
        ] {
            let parsed = parse_relations_config(
                &format!("relations:\n  {field}: [' Recurred  From: ', recurred to, useful]\n"),
                Path::new("/config.yml"),
            ).unwrap();
            assert!(parsed.label_effect("recurred from").is_none());
            assert!(parsed.label_effect("recurred to").is_none());
            assert!(parsed.label_effect("useful").is_some());
            assert_eq!(parsed.warnings.len(), 2);
            assert!(parsed
                .warnings
                .iter()
                .all(|w| w.contains(field)
                    && w.contains("reserved for recurring")));
        }
    }

    #[test]
    fn an_agent_wait_label_has_an_effect_beside_or_without_an_offer() {
        let parsed = parse_relations_config(
            "relations:\n  cancel_labels: [duplicate of]\n  successor_labels: [starts after]\n  agent_wait_labels: [Starts After, gated by]\n",
            Path::new("/config.yml"),
        )
        .expect("valid policy");
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        let facts = |key| {
            (
                parsed.is_agent_wait_label(key),
                parsed.has_effect(key),
                parsed.label_effect(key),
            )
        };
        assert_eq!(
            facts("starts after"),
            (true, true, Some(LabelEffect::Successor))
        );
        assert_eq!(facts("gated by"), (true, true, None));
        assert_eq!(
            facts("duplicate of"),
            (false, true, Some(LabelEffect::Cancel))
        );
        assert_eq!(facts("see also"), (false, false, None));
        assert_eq!(
            parsed
                .effect_labels()
                .map(|label| &*label.key)
                .collect::<Vec<_>>(),
            ["duplicate of", "starts after", "starts after", "gated by"]
        );
    }

    #[test]
    fn cancel_labels_are_ordered_normalized_and_deduplicated() {
        let parsed = parse_relations_config(
            "relations:\n  cancel_labels:\n    - ' Duplicate  Of:'\n    - DUPLICATE OF\n    - 'superseded by'\n",
            Path::new("/config.yml"),
        )
        .expect("valid policy");
        assert_eq!(
            parsed.cancel_labels,
            [
                CancelLabel {
                    key: "duplicate of".into(),
                    name: "Duplicate Of".into(),
                    dependents: DependentsPolicy::Free,
                },
                CancelLabel {
                    key: "superseded by".into(),
                    name: "superseded by".into(),
                    dependents: DependentsPolicy::Free,
                },
            ]
        );
        assert!(parsed.is_cancel_label("duplicate of"));
        assert_eq!(
            parsed.cancel_label_for_inverse("duplicated by"),
            Some("Duplicate Of")
        );
        assert!(!parsed.is_cancel_label("duplicated by"));
    }

    #[test]
    fn close_policy_drops_overlaps_and_inverse_lookup_reports_effect() {
        let parsed = parse_relations_config(
            "relations:\n  cancel_labels:\n    - duplicate of\n    - implemented by\n  complete_labels:\n    - implemented by\n    - verified by\n",
            Path::new("/config.yml"),
        )
        .expect("valid policy with an overlap");
        assert_eq!(
            parsed.warnings,
            ["relations: “implemented by” is in both cancel_labels and complete_labels in /config.yml; it closes nothing"]
        );
        assert_eq!(
            parsed.close_effect("duplicate of"),
            Some(CloseEffect::Cancel)
        );
        assert_eq!(parsed.close_effect("implemented by"), None);
        assert_eq!(
            parsed.close_effect("verified by"),
            Some(CloseEffect::Complete)
        );
        assert_eq!(
            parsed.close_label_for_inverse("duplicated by"),
            Some(("duplicate of", CloseEffect::Cancel))
        );
        assert_eq!(
            parsed.close_label_for_inverse("verifies"),
            Some(("verified by", CloseEffect::Complete))
        );
        assert_eq!(parsed.cancel_label_for_inverse("verifies"), None);
    }

    #[test]
    fn merge_labels_parse_and_participate_in_four_list_overlap() {
        let parsed = parse_relations_config(
            "relations:\n  cancel_labels: [duplicate of]\n  complete_labels: [implemented by, superseded by]\n  successor_labels: [starts after]\n  merge_labels: [' Merged  Into: ', duplicate of, starts after, superseded by]\n",
            Path::new("/config.yml"),
        )
        .expect("valid merge policy");
        assert_eq!(
            parsed.merge_labels,
            [CancelLabel {
                key: "merged into".into(),
                name: "Merged Into".into(),
                dependents: DependentsPolicy::Free,
            }]
        );
        assert_eq!(
            parsed.label_effect("merged into"),
            Some(LabelEffect::Merge)
        );
        assert_eq!(
            parsed.close_effect("merged into"),
            Some(CloseEffect::Merge)
        );
        assert_eq!(
            parsed.label_for_inverse("merged from"),
            Some(("Merged Into", LabelEffect::Merge))
        );
        assert_eq!(
            parsed.close_label_for_inverse("merged from"),
            Some(("Merged Into", CloseEffect::Merge))
        );
        assert_eq!(
            parsed.warnings,
            [
                "relations: “duplicate of” is in merge_labels and another effect list in /config.yml; it has no effect",
                "relations: “superseded by” is in merge_labels and another effect list in /config.yml; it has no effect",
                "relations: “starts after” is in merge_labels and another effect list in /config.yml; it has no effect",
            ]
        );
        assert!(!parsed.is_successor_label("starts after"));
        assert!(!parsed.is_complete_label("superseded by"));
        assert!(!parsed.is_cancel_label("duplicate of"));
        assert!(!parsed.is_cancel_label("superseded by"));
    }

    fn waits(lists: &str) -> RelationsConfig {
        parse_relations_config(
            &format!("relations:\n{lists}"),
            Path::new("/config.yml"),
        )
        .expect("a wrong list is only a warning")
    }

    fn names(labels: &[CancelLabel]) -> Vec<&str> {
        labels.iter().map(|label| &*label.name).collect()
    }

    #[test]
    fn a_successor_label_may_hold_an_agent_too() {
        let parsed = waits(
            "  successor_labels: [starts after]\n  \
             agent_wait_labels: [' Starts  After: ', waits for, waits for]\n",
        );
        assert_eq!(
            names(&parsed.agent_wait_labels),
            ["Starts After", "waits for"]
        );
        assert_eq!(names(&parsed.successor_labels), ["starts after"]);
        assert_eq!(parsed.agent_wait_error, None);
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        assert_eq!(
            parsed.label_effect("starts after"),
            Some(LabelEffect::Successor)
        );
    }

    #[test]
    fn a_list_without_agent_wait_labels_has_no_error() {
        for lists in [
            "  cancel_labels: []\n",
            "  agent_wait_labels: null\n",
            "  agent_wait_labels: []\n",
            // Another list's mistake launches nothing early.
            "  cancel_labels: 7\n  agent_wait_labels: [starts after]\n",
            "  cancel_labels: [a]\n  complete_labels: [a]\n",
        ] {
            assert_eq!(waits(lists).agent_wait_error, None, "{lists}");
        }
    }

    #[test]
    fn a_wait_label_that_is_lost_is_an_error() {
        for (lists, error) in [
            ("  agent_wait_labels: starts after\n", "agent_wait_labels"),
            ("  agent_wait_labels: [starts after, 7]\n", "entry 2"),
            (
                "  agent_wait_labels: [starts after]\n  \
                 cancel_labels: [starts after]\n",
                "relations: “starts after” is in agent_wait_labels and also \
                 in cancel_labels in /config.yml",
            ),
            (
                "  agent_wait_labels: [starts after]\n  \
                 successor_labels: [starts after]\n  \
                 merge_labels: [starts after]\n",
                "relations: “starts after” is in agent_wait_labels and also \
                 in successor_labels, merge_labels in /config.yml",
            ),
        ] {
            let parsed = waits(lists);
            let found = parsed.agent_wait_error.as_deref().unwrap_or_default();
            assert!(found.contains(error), "{lists}: {found}");
            assert!(!found.contains("; "), "{lists}: {found}");
            assert_eq!(parsed.warnings.len(), 1, "{:?}", parsed.warnings);
            assert!(parsed.warnings[0].contains(found), "{found}");
        }
    }

    #[test]
    fn a_wait_label_in_a_third_list_loses_every_effect() {
        let parsed = waits(
            "  agent_wait_labels: [starts after, waits for]\n  \
             successor_labels: [starts after]\n  \
             complete_labels: [starts after]\n",
        );
        assert_eq!(names(&parsed.agent_wait_labels), ["waits for"]);
        assert!(parsed.successor_labels.is_empty());
        assert!(parsed.complete_labels.is_empty());
    }

    #[test]
    fn invalid_merge_policy_fails_toward_no_merge() {
        let parsed = parse_relations_config(
            "relations:\n  merge_labels: ['good label', 1, 'bad | label']\n",
            Path::new("/config.yml"),
        )
        .expect("invalid merge entries are warnings");
        assert_eq!(parsed.merge_labels.len(), 1);
        assert_eq!(parsed.merge_labels[0].key, "good label");
        assert_eq!(parsed.warnings.len(), 2);
        let invalid_list = parse_relations_config(
            "relations:\n  merge_labels: not-a-list\n",
            Path::new("/config.yml"),
        )
        .expect("invalid list is a warning");
        assert!(invalid_list.merge_labels.is_empty());
        assert_eq!(invalid_list.warnings.len(), 1);
    }

    #[test]
    fn invalid_cancel_entries_warn_and_keep_valid_peers() {
        let parsed = parse_relations_config(
            "relations:\n  linked_from_lines: 'yes'\n  cancel_labels:\n    - duplicate of\n    - duplicate of: true\n    - 1\n    - 'bad | label'\n",
            Path::new("/config.yml"),
        )
        .expect("cancel-label problems are not config errors");
        assert!(parsed.linked_from_lines);
        assert_eq!(parsed.cancel_labels.len(), 1);
        assert_eq!(parsed.cancel_labels[0].key, "duplicate of");
        assert_eq!(parsed.warnings.len(), 4);
        assert!(parsed.warnings[0].starts_with("relations.linked_from_lines"));
    }

    #[test]
    fn missing_file_loads_defaults() {
        let settings =
            load_relations_config(Path::new("/definitely/missing/config.yml"))
                .expect("missing file gives defaults");
        assert_eq!(settings, RelationsConfig::default());
    }
}
