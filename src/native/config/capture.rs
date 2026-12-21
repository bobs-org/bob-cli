//! Saved-template shelf capacity, editor type leads and accelerators,
//! route scopes, the task-tag catalog, and copy template (`capture:`
//! block).
use std::{collections::BTreeMap, path::Path};

use crate::native::{
    capture_language::{
        parse_for_editor, selector_slug, EditorMode, RouteScopeKind, SpanKind,
    },
    clock_tags,
    plan_budget::normalize_component,
    task_tags::{self, ConfiguredTaskTag, TaskTagCatalog},
};

/// Default shelf capacity: fills the stash's one-key accelerator alphabet.
pub(crate) const DEFAULT_MAX_SAVED_TEMPLATES: u32 = 36;

/// `capture.max_saved_templates`, tolerant like the other capture-adjacent
/// loaders: missing or null means the default, `0` turns saving off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaptureConfig {
    pub(crate) max_saved_templates: u32,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            max_saved_templates: DEFAULT_MAX_SAVED_TEMPLATES,
        }
    }
}

/// Which clipboard history source `%c<N>` reads.
///
/// `auto` prefers Alfred, then Clipy, on macOS. `command` reads
/// `clipboard_history_command`. Parsed independently of
/// `max_saved_templates`: a bad value in one never changes how the other
/// loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ClipboardHistorySetting {
    #[default]
    Auto,
    Alfred,
    Clipy,
    Command,
    Off,
}

impl ClipboardHistorySetting {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Alfred => "alfred",
            Self::Clipy => "clipy",
            Self::Command => "command",
            Self::Off => "off",
        }
    }
}

/// The two `capture` clipboard keys, loaded independently of
/// `max_saved_templates`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipboardHistoryConfig {
    pub(crate) setting: ClipboardHistorySetting,
    /// Whether `capture.clipboard_history` was authored in the config.
    /// Status reports use this to distinguish the `auto` default from an
    /// explicit config selection.
    pub(crate) setting_configured: bool,
    pub(crate) command: Vec<String>,
}

/// A configured editor-only title lead for a task type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeLead {
    /// The spelling used as the key in `capture.type_leads`.
    pub(crate) name: String,
    pub(crate) text: String,
}

/// Independently loaded `capture.type_leads` entries and bounded warnings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct TypeLeadsConfig {
    pub(crate) leads: BTreeMap<String, TypeLead>,
    pub(crate) warnings: Vec<String>,
}

/// A configured one-letter menu key for a task type. `None` explicitly
/// clears an accelerator inherited from an earlier config layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeAccelerator {
    pub(crate) name: String,
    pub(crate) letter: Option<char>,
}

/// Independently loaded `capture.type_accelerators` entries and bounded
/// warnings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct TypeAcceleratorsConfig {
    pub(crate) accelerators: BTreeMap<String, TypeAccelerator>,
    pub(crate) warnings: Vec<String>,
}

/// Independently loaded digit-to-kind route scopes and their optional
/// unique-expansion setting.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct RouteScopesConfig {
    pub(crate) scopes: BTreeMap<char, RouteScopeKind>,
    pub(crate) expand_unique: bool,
    pub(crate) warnings: Vec<String>,
}

/// Independently loaded `capture.tags`: the task-tag catalog and bounded
/// warnings. A missing or null key is Bob's built-in catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskTagsConfig {
    pub(crate) catalog: TaskTagCatalog,
    pub(crate) warnings: Vec<String>,
    /// True when the YAML mapping contains a `capture.tags` key, including
    /// `null` and a present empty or malformed list. False when the file,
    /// `capture:` mapping, or `tags` key is absent.
    pub(crate) key_present: bool,
}

impl Default for TaskTagsConfig {
    fn default() -> Self {
        Self {
            catalog: TaskTagCatalog::builtin(),
            warnings: Vec::new(),
            key_present: false,
        }
    }
}

/// Independently loaded `capture.copy_template`. A missing or null value
/// is unset. A bad value never changes how sibling capture keys load, and
/// is reported only when `bob capture -y` asks for the template.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum CopyTemplateConfig {
    #[default]
    Unset,
    Template(String),
    Invalid(String),
}

const TYPE_LEAD_WARNING_LIMIT: usize = 24;
const TYPE_LEAD_WARNING_CHARS: usize = 180;
const TYPE_ACCELERATOR_WARNING_LIMIT: usize = TYPE_LEAD_WARNING_LIMIT;
const TYPE_ACCELERATOR_WARNING_CHARS: usize = TYPE_LEAD_WARNING_CHARS;
const ROUTE_SCOPE_WARNING_LIMIT: usize = 24;
const ROUTE_SCOPE_WARNING_CHARS: usize = 180;
const TASK_TAG_WARNING_LIMIT: usize = 24;
const TASK_TAG_WARNING_CHARS: usize = 180;
/// A configured tag description is one menu line.
const TASK_TAG_DESCRIPTION_CHARS: usize = 120;

impl Default for ClipboardHistoryConfig {
    fn default() -> Self {
        Self {
            setting: ClipboardHistorySetting::Auto,
            setting_configured: false,
            command: Vec::new(),
        }
    }
}

impl CaptureConfig {
    pub(crate) fn max_saved_templates(&self) -> u32 {
        self.max_saved_templates
    }
}

pub(crate) fn load_capture_config(
    path: &Path,
) -> Result<CaptureConfig, super::ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CaptureConfig::default());
        }
        Err(error) => {
            return Err(super::ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_capture_config(&text, path)
}

fn parse_capture_config(
    text: &str,
    path: &Path,
) -> Result<CaptureConfig, super::ConfigError> {
    let config: super::RawConfig =
        serde_yaml::from_str(text).map_err(|error| {
            super::ConfigError::Invalid(format!(
                "parse {}: {error}",
                path.display()
            ))
        })?;
    let path_display = path.display();
    let defaults = CaptureConfig::default();

    let Some(capture) = config.capture else {
        return Ok(defaults);
    };
    if capture.is_null() {
        return Ok(defaults);
    }
    let serde_yaml::Value::Mapping(ref mapping) = capture else {
        return Err(super::ConfigError::Invalid(format!(
            "capture in {path_display} must be a mapping"
        )));
    };

    let key = serde_yaml::Value::String("max_saved_templates".to_string());
    let value = mapping.get(&key).cloned();
    let Some(value) = value else {
        return Ok(defaults);
    };
    if value.is_null() {
        return Ok(defaults);
    }
    let number = match &value {
        serde_yaml::Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                int
            } else if let Some(uint) = number.as_u64()
                && let Ok(int) = i64::try_from(uint)
            {
                int
            } else {
                return Err(super::ConfigError::Invalid(format!(
                    "capture.max_saved_templates in {path_display} must be an integer from 0 to 36; got {value:?}"
                )));
            }
        }
        _ => {
            return Err(super::ConfigError::Invalid(format!(
                "capture.max_saved_templates in {path_display} must be an integer from 0 to 36; got {}",
                render_scalar(&value)
            )));
        }
    };
    if !(0..=36).contains(&number) {
        return Err(super::ConfigError::Invalid(format!(
            "capture.max_saved_templates in {path_display} must be an integer from 0 to 36; got {number}"
        )));
    }
    Ok(CaptureConfig {
        max_saved_templates: u32::try_from(number).expect("range checked"),
    })
}

pub(crate) fn load_clipboard_history_config(
    path: &Path,
) -> Result<ClipboardHistoryConfig, super::ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ClipboardHistoryConfig::default());
        }
        Err(error) => {
            return Err(super::ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_clipboard_history_config(&text, path)
}

/// Read `capture.type_leads` without allowing its errors to affect any other
/// config consumer. A missing file and a syntactically invalid YAML file both
/// produce no leads; the latter is already reported by the config loaders
/// that own the whole-file parse.
pub(crate) fn load_type_leads_config(path: &Path) -> TypeLeadsConfig {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return TypeLeadsConfig::default();
        }
        Err(error) => {
            let mut config = TypeLeadsConfig::default();
            push_type_lead_warning(
                &mut config.warnings,
                format!("capture.type_leads: could not read config: {error}"),
            );
            return config;
        }
    };
    parse_type_leads_config(&text)
}

/// Read type leads and accelerators from one config-file read for a
/// `capture-complete` request.
pub(crate) fn load_type_capture_configs(
    path: &Path,
) -> (TypeLeadsConfig, TypeAcceleratorsConfig) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                TypeLeadsConfig::default(),
                TypeAcceleratorsConfig::default(),
            );
        }
        Err(error) => {
            let mut leads = TypeLeadsConfig::default();
            push_type_lead_warning(
                &mut leads.warnings,
                format!("capture.type_leads: could not read config: {error}"),
            );
            let mut accelerators = TypeAcceleratorsConfig::default();
            push_type_accelerator_warning(
                &mut accelerators.warnings,
                format!(
                    "capture.type_accelerators: could not read config: {error}"
                ),
            );
            return (leads, accelerators);
        }
    };
    (
        parse_type_leads_config(&text),
        parse_type_accelerators_config(&text),
    )
}

/// Read `capture.type_accelerators` independently of sibling capture keys.
pub(crate) fn load_type_accelerators_config(
    path: &Path,
) -> TypeAcceleratorsConfig {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return TypeAcceleratorsConfig::default();
        }
        Err(error) => {
            let mut config = TypeAcceleratorsConfig::default();
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "capture.type_accelerators: could not read config: {error}"
                ),
            );
            return config;
        }
    };
    parse_type_accelerators_config(&text)
}

/// Read `capture.route_scopes` and `capture.route_scope_expand`
/// independently. Invalid entries are warned and skipped without changing
/// other capture settings.
pub(crate) fn load_route_scopes_config(path: &Path) -> RouteScopesConfig {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return RouteScopesConfig::default();
        }
        Err(error) => {
            let mut config = RouteScopesConfig::default();
            push_route_scope_warning(
                &mut config.warnings,
                format!("capture.route_scopes: could not read config: {error}"),
            );
            return config;
        }
    };
    parse_route_scopes_config(&text)
}

fn parse_route_scopes_config(text: &str) -> RouteScopesConfig {
    let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(text) else {
        return RouteScopesConfig::default();
    };
    route_scopes_from_root(&root)
}

fn route_scopes_from_root(root: &serde_yaml::Value) -> RouteScopesConfig {
    let capture_key = serde_yaml::Value::String("capture".into());
    let Some(capture) = root
        .as_mapping()
        .and_then(|root| root.get(&capture_key))
        .and_then(serde_yaml::Value::as_mapping)
    else {
        return RouteScopesConfig::default();
    };

    let mut config = RouteScopesConfig::default();
    let scopes_key = serde_yaml::Value::String("route_scopes".into());
    if let Some(raw_scopes) = capture.get(&scopes_key)
        && !raw_scopes.is_null()
    {
        let Some(raw_scopes) = raw_scopes.as_mapping() else {
            push_route_scope_warning(
                &mut config.warnings,
                "capture.route_scopes must be a mapping; ignoring all scopes"
                    .into(),
            );
            return parse_route_scope_expansion(capture, config);
        };
        let mut entries =
            BTreeMap::<char, Vec<(String, RouteScopeKind)>>::new();
        for (raw_key, raw_kind) in raw_scopes {
            let shown = render_scalar(raw_key);
            let key_text = match raw_key {
                serde_yaml::Value::String(value) => value.clone(),
                serde_yaml::Value::Number(value) => value.to_string(),
                _ => String::new(),
            };
            let mut chars = key_text.chars();
            let Some(key) = chars.next().filter(|key| matches!(key, '1'..='9'))
            else {
                push_route_scope_warning(
                    &mut config.warnings,
                    format!(
                        "capture.route_scopes.<{shown}> must be one digit from 1 to 9; skipping"
                    ),
                );
                continue;
            };
            if chars.next().is_some() {
                push_route_scope_warning(
                    &mut config.warnings,
                    format!(
                        "capture.route_scopes.<{shown}> must be one digit from 1 to 9; skipping"
                    ),
                );
                continue;
            }
            let Some(kind) =
                raw_kind.as_str().and_then(RouteScopeKind::from_slug)
            else {
                push_route_scope_warning(
                    &mut config.warnings,
                    format!(
                        "capture.route_scopes.{key} must be album, notebook, prose, leaf, root, project, or area; skipping"
                    ),
                );
                continue;
            };
            entries.entry(key).or_default().push((shown, kind));
        }
        for (key, rows) in entries {
            if rows.len() != 1 {
                let keys = rows
                    .iter()
                    .map(|(shown, _)| format!("capture.route_scopes.<{shown}>"))
                    .collect::<Vec<_>>()
                    .join(" and ");
                push_route_scope_warning(
                    &mut config.warnings,
                    format!(
                        "{keys} resolve to the same digit {key}; skipping all"
                    ),
                );
                continue;
            }
            config.scopes.insert(key, rows[0].1);
        }
    }
    parse_route_scope_expansion(capture, config)
}

fn parse_route_scope_expansion(
    capture: &serde_yaml::Mapping,
    mut config: RouteScopesConfig,
) -> RouteScopesConfig {
    let key = serde_yaml::Value::String("route_scope_expand".into());
    let Some(value) = capture.get(&key) else {
        return config;
    };
    if value.is_null() || value.as_str() == Some("off") {
        return config;
    }
    if value.as_str() == Some("unique") {
        config.expand_unique = true;
    } else {
        push_route_scope_warning(
            &mut config.warnings,
            "capture.route_scope_expand must be off or unique; ignoring expansion"
                .into(),
        );
    }
    config
}

fn push_route_scope_warning(warnings: &mut Vec<String>, warning: String) {
    if warnings.len() >= ROUTE_SCOPE_WARNING_LIMIT {
        return;
    }
    let mut chars = warning.chars();
    let bounded = chars
        .by_ref()
        .take(ROUTE_SCOPE_WARNING_CHARS)
        .collect::<String>();
    warnings.push(if chars.next().is_some() {
        format!("{bounded}…")
    } else {
        bounded
    });
}

/// Read `capture.tags` independently of sibling capture keys. A missing
/// file, a missing or null key, and a syntactically invalid YAML file (the
/// whole-file loaders report that) all yield the built-in catalog. A
/// present list is authoritative for menu membership, order, descriptions,
/// and accelerators (see [`TaskTagCatalog::configured`]); each bad entry,
/// or bad field of an entry, warns and is skipped without dropping the
/// rest of the list.
pub(crate) fn load_task_tags_config(path: &Path) -> TaskTagsConfig {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return TaskTagsConfig::default();
        }
        Err(error) => {
            let mut config = TaskTagsConfig::default();
            push_task_tag_warning(
                &mut config.warnings,
                format!("capture.tags: could not read config: {error}"),
            );
            return config;
        }
    };
    parse_task_tags_config(&text, path)
}

/// Read the route scopes ([`load_route_scopes_config`]) and the task-tag
/// catalog ([`load_task_tags_config`]) from one config-file read and one
/// YAML parse, for the capture surfaces that need both on every keystroke.
/// Each keeps its own independent semantics and warnings.
pub(crate) fn load_route_scopes_and_task_tags(
    path: &Path,
) -> (RouteScopesConfig, TaskTagsConfig) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (RouteScopesConfig::default(), TaskTagsConfig::default());
        }
        Err(error) => {
            let mut scopes = RouteScopesConfig::default();
            push_route_scope_warning(
                &mut scopes.warnings,
                format!("capture.route_scopes: could not read config: {error}"),
            );
            let mut tags = TaskTagsConfig::default();
            push_task_tag_warning(
                &mut tags.warnings,
                format!("capture.tags: could not read config: {error}"),
            );
            return (scopes, tags);
        }
    };
    let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(&text) else {
        return (RouteScopesConfig::default(), TaskTagsConfig::default());
    };
    (
        route_scopes_from_root(&root),
        task_tags_from_root(&root, path),
    )
}

/// One `capture.tags` entry that passed the per-entry checks, with its
/// 1-based position for warnings.
struct TaskTagCandidate {
    position: usize,
    name: String,
    description: Option<String>,
    accelerator: Option<char>,
}

fn parse_task_tags_config(text: &str, path: &Path) -> TaskTagsConfig {
    let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(text) else {
        return TaskTagsConfig::default();
    };
    task_tags_from_root(&root, path)
}

fn task_tags_from_root(
    root: &serde_yaml::Value,
    path: &Path,
) -> TaskTagsConfig {
    let capture_key = serde_yaml::Value::String("capture".into());
    let Some(capture) = root
        .as_mapping()
        .and_then(|root| root.get(&capture_key))
        .and_then(serde_yaml::Value::as_mapping)
    else {
        return TaskTagsConfig::default();
    };
    let tags_key = serde_yaml::Value::String("tags".into());
    let Some(raw_tags) = capture.get(&tags_key) else {
        return TaskTagsConfig::default();
    };
    if raw_tags.is_null() {
        return TaskTagsConfig {
            catalog: TaskTagCatalog::builtin(),
            warnings: Vec::new(),
            key_present: true,
        };
    }
    let mut warnings = Vec::new();
    let Some(raw_tags) = raw_tags.as_sequence() else {
        push_task_tag_warning(
            &mut warnings,
            "capture.tags must be a list of tags; using the built-in tags"
                .into(),
        );
        return TaskTagsConfig {
            catalog: TaskTagCatalog::builtin(),
            warnings,
            key_present: true,
        };
    };

    // The `types:` vocabulary is read only when an entry could collide
    // with it: reserved built-ins can never be type names.
    let mut type_names: Option<Vec<(String, String)>> = None;
    let mut candidates: Vec<TaskTagCandidate> = Vec::new();
    for (index, raw_entry) in raw_tags.iter().enumerate() {
        let position = index + 1;
        let Some(candidate) =
            parse_task_tag_entry(position, raw_entry, &mut warnings)
        else {
            continue;
        };
        let name = candidate.name.as_str();
        if let Some(first) = candidates
            .iter()
            .find(|seen| seen.name.eq_ignore_ascii_case(name))
        {
            push_task_tag_warning(
                &mut warnings,
                format!(
                    "capture.tags entry {position} (`{name}`) repeats entry {} (`{}`); skipping it",
                    first.position, first.name
                ),
            );
            continue;
        }
        if !task_tags::is_reserved(name) {
            let types = type_names
                .get_or_insert_with(|| configured_type_names(root, path));
            if let Some(type_name) = colliding_type(name, types) {
                push_task_tag_warning(
                    &mut warnings,
                    format!(
                        "capture.tags entry {position} (`{name}`) names the task type `{type_name}` under `types:`; a tag cannot share a type's name, so skipping it"
                    ),
                );
                continue;
            }
        }
        candidates.push(candidate);
    }

    let mut claims: BTreeMap<char, Vec<usize>> = BTreeMap::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if let Some(letter) = candidate.accelerator {
            claims.entry(letter).or_default().push(index);
        }
    }
    for (letter, claimants) in claims {
        if claimants.len() < 2 {
            continue;
        }
        let labels = claimants
            .iter()
            .map(|&index| {
                let candidate = &candidates[index];
                format!("{} (`{}`)", candidate.position, candidate.name)
            })
            .collect::<Vec<_>>()
            .join(" and ");
        push_task_tag_warning(
            &mut warnings,
            format!(
                "capture.tags entries {labels} claim the same accelerator {letter:?}; ignoring it on each"
            ),
        );
        for index in claimants {
            candidates[index].accelerator = None;
        }
    }

    TaskTagsConfig {
        catalog: TaskTagCatalog::configured(
            candidates
                .into_iter()
                .map(|candidate| ConfiguredTaskTag {
                    name: candidate.name,
                    description: candidate.description,
                    accelerator: candidate.accelerator,
                })
                .collect(),
        ),
        warnings,
        key_present: true,
    }
}

/// Validate one `capture.tags` entry: a bare tag name, or a mapping with
/// `tag` and optional `description` and `accelerator`. A bad name skips the
/// entry; a bad description or accelerator is dropped and the tag kept.
fn parse_task_tag_entry(
    position: usize,
    raw_entry: &serde_yaml::Value,
    warnings: &mut Vec<String>,
) -> Option<TaskTagCandidate> {
    let (name, fields) = match raw_entry {
        serde_yaml::Value::String(name) => (name.clone(), None),
        serde_yaml::Value::Mapping(fields) => {
            let tag_key = serde_yaml::Value::String("tag".into());
            let Some(serde_yaml::Value::String(name)) = fields.get(&tag_key)
            else {
                push_task_tag_warning(
                    warnings,
                    format!(
                        "capture.tags entry {position} needs a `tag` name string; skipping it"
                    ),
                );
                return None;
            };
            (name.clone(), Some(fields))
        }
        other => {
            push_task_tag_warning(
                warnings,
                format!(
                    "capture.tags entry {position} must be a tag name or a mapping with `tag`; got {}, skipping it",
                    render_scalar(other)
                ),
            );
            return None;
        }
    };
    if !task_tags::valid_tag_name(&name) {
        let problem = if name.starts_with('#') {
            "must omit the leading `#`".to_string()
        } else {
            "is not a tag name (ASCII letters, digits, `_`, `-`, and `/` between segments, with at least one non-digit)".to_string()
        };
        push_task_tag_warning(
            warnings,
            format!(
                "capture.tags entry {position} ({name:?}) {problem}; skipping it"
            ),
        );
        return None;
    }
    if let Some(owned) = task_tags::bob_owned_tag(&name) {
        push_task_tag_warning(
            warnings,
            format!(
                "capture.tags entry {position} (`{name}`) is Bob's own tag: {}; skipping it",
                owned.owner
            ),
        );
        return None;
    }
    if let Some(retired) = task_tags::retired_agent_tag(&name) {
        push_task_tag_warning(
            warnings,
            format!(
                "capture.tags entry {position} (`{name}`) is a retired agent request tag; {}; skipping it",
                crate::native::agent_tags::retired_capture_message(retired)
            ),
        );
        return None;
    }
    let mut candidate = TaskTagCandidate {
        position,
        name,
        description: None,
        accelerator: None,
    };
    let Some(fields) = fields else {
        return Some(candidate);
    };
    for (raw_key, value) in fields {
        let key = raw_key.as_str().unwrap_or_default();
        match key {
            "tag" => {}
            "description" => {
                candidate.description =
                    task_tag_description(&candidate, value, warnings);
            }
            "accelerator" => {
                candidate.accelerator =
                    task_tag_accelerator(&candidate, value, warnings);
            }
            _ => push_task_tag_warning(
                warnings,
                format!(
                    "capture.tags entry {position} (`{}`) has unknown key {}; ignoring it",
                    candidate.name,
                    render_scalar(raw_key)
                ),
            ),
        }
    }
    Some(candidate)
}

fn task_tag_description(
    candidate: &TaskTagCandidate,
    value: &serde_yaml::Value,
    warnings: &mut Vec<String>,
) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let text = value.as_str().map(str::trim);
    let valid = text.filter(|text| {
        text.chars().count() <= TASK_TAG_DESCRIPTION_CHARS
            && !text.chars().any(|ch| {
                ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')
            })
    });
    match valid {
        Some("") => None,
        Some(text) => Some(text.to_string()),
        None => {
            push_task_tag_warning(
                warnings,
                format!(
                    "capture.tags entry {} (`{}`) description must be one line of at most {TASK_TAG_DESCRIPTION_CHARS} characters; ignoring it",
                    candidate.position, candidate.name
                ),
            );
            None
        }
    }
}

fn task_tag_accelerator(
    candidate: &TaskTagCandidate,
    value: &serde_yaml::Value,
    warnings: &mut Vec<String>,
) -> Option<char> {
    if value.is_null() {
        return None;
    }
    let letter = value
        .as_str()
        .filter(|raw| raw.len() == 1)
        .and_then(|raw| raw.chars().next())
        .filter(char::is_ascii_alphabetic)
        .map(|letter| letter.to_ascii_lowercase());
    match letter {
        Some(letter)
            if candidate.name.to_ascii_lowercase().contains(letter) =>
        {
            Some(letter)
        }
        _ => {
            push_task_tag_warning(
                warnings,
                format!(
                    "capture.tags entry {} (`{}`) accelerator must be one ASCII letter of the tag name; ignoring it",
                    candidate.position, candidate.name
                ),
            );
            None
        }
    }
}

/// `(key, name)` for each configured `types:` entry, or nothing when the
/// block is missing or invalid (its own loader reports that).
fn configured_type_names(
    root: &serde_yaml::Value,
    path: &Path,
) -> Vec<(String, String)> {
    super::themes::themes_config_from_value(root, path)
        .ok()
        .flatten()
        .map(|themes| {
            themes
                .entries
                .into_iter()
                .map(|entry| (entry.key, entry.name))
                .collect()
        })
        .unwrap_or_default()
}

/// The configured type an edge `#<name>` would resolve to, matched the way
/// capture resolves type markers: the lowercase name, or with `-` read as
/// a space.
fn colliding_type<'t>(
    name: &str,
    types: &'t [(String, String)],
) -> Option<&'t str> {
    let key = normalize_component(name);
    let spaced = key.replace('-', " ");
    types
        .iter()
        .find(|(type_key, _)| *type_key == key || *type_key == spaced)
        .map(|(_, type_name)| type_name.as_str())
}

fn push_task_tag_warning(warnings: &mut Vec<String>, warning: String) {
    if warnings.len() >= TASK_TAG_WARNING_LIMIT {
        return;
    }
    let mut chars = warning.chars();
    let bounded = chars
        .by_ref()
        .take(TASK_TAG_WARNING_CHARS)
        .collect::<String>();
    warnings.push(if chars.next().is_some() {
        format!("{bounded}…")
    } else {
        bounded
    });
}

/// Read `capture.copy_template` without allowing its errors to affect any
/// other config consumer. A missing file, a missing key, and a null value
/// are unset. A non-string or empty string is invalid, reported later by
/// `-y`. A syntactically invalid YAML file is unset here; loaders that own
/// the whole-file parse already report that.
pub(crate) fn load_copy_template_config(path: &Path) -> CopyTemplateConfig {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CopyTemplateConfig::Unset;
        }
        Err(error) => {
            return CopyTemplateConfig::Invalid(format!(
                "could not read config: {error}"
            ));
        }
    };
    parse_copy_template_config(&text)
}

fn parse_copy_template_config(text: &str) -> CopyTemplateConfig {
    let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(text) else {
        return CopyTemplateConfig::Unset;
    };
    let Some(root) = root.as_mapping() else {
        return CopyTemplateConfig::Unset;
    };
    let capture_key = serde_yaml::Value::String("capture".to_string());
    let Some(capture) = root.get(&capture_key) else {
        return CopyTemplateConfig::Unset;
    };
    if capture.is_null() {
        return CopyTemplateConfig::Unset;
    }
    let Some(capture) = capture.as_mapping() else {
        return CopyTemplateConfig::Unset;
    };
    let template_key = serde_yaml::Value::String("copy_template".to_string());
    let Some(value) = capture.get(&template_key) else {
        return CopyTemplateConfig::Unset;
    };
    if value.is_null() {
        return CopyTemplateConfig::Unset;
    }
    let serde_yaml::Value::String(template) = value else {
        return CopyTemplateConfig::Invalid(format!(
            "must be a string; got {}",
            render_scalar(value)
        ));
    };
    if template.is_empty() {
        return CopyTemplateConfig::Invalid("must not be empty".to_string());
    }
    CopyTemplateConfig::Template(template.clone())
}

fn parse_type_leads_config(text: &str) -> TypeLeadsConfig {
    let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(text) else {
        return TypeLeadsConfig::default();
    };
    let Some(root) = root.as_mapping() else {
        return TypeLeadsConfig::default();
    };
    let capture_key = serde_yaml::Value::String("capture".to_string());
    let Some(capture) = root
        .get(&capture_key)
        .and_then(serde_yaml::Value::as_mapping)
    else {
        return TypeLeadsConfig::default();
    };
    let leads_key = serde_yaml::Value::String("type_leads".to_string());
    let Some(raw_leads) = capture.get(&leads_key) else {
        return TypeLeadsConfig::default();
    };
    if raw_leads.is_null() {
        return TypeLeadsConfig::default();
    }

    let mut config = TypeLeadsConfig::default();
    let serde_yaml::Value::Mapping(raw_leads) = raw_leads else {
        push_type_lead_warning(
            &mut config.warnings,
            "capture.type_leads must be a mapping; ignoring all leads".into(),
        );
        return config;
    };

    let mut entries = Vec::new();
    let mut names_by_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (raw_name, raw_text) in raw_leads {
        let serde_yaml::Value::String(name) = raw_name else {
            let shown = render_scalar(raw_name);
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "capture.type_leads.<{shown}> must use a string type name; skipping"
                ),
            );
            continue;
        };
        let key = normalize_component(name);
        if key.is_empty() {
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "capture.type_leads.{name} must normalize to a non-empty type name; skipping"
                ),
            );
            continue;
        }
        if let Some(family) =
            crate::native::reserved_tags::reserved_type_family(name)
        {
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "capture.type_leads.{name} is reserved for {}; skipping",
                    family.short_label()
                ),
            );
            continue;
        }
        names_by_key
            .entry(key.clone())
            .or_default()
            .push(name.clone());
        entries.push((key, name.clone(), raw_text));
    }

    let mut duplicated = BTreeMap::new();
    for (key, names) in names_by_key {
        if names.len() > 1 {
            let labels = names
                .iter()
                .map(|name| format!("capture.type_leads.{name}"))
                .collect::<Vec<_>>()
                .join(" and ");
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "{labels} normalize to the same type key {key:?}; skipping all"
                ),
            );
            duplicated.insert(key, ());
        }
    }

    for (key, name, raw_text) in entries {
        if duplicated.contains_key(&key) {
            continue;
        }
        if raw_text.is_null() {
            continue;
        }
        let serde_yaml::Value::String(raw_text) = raw_text else {
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "capture.type_leads.{name} must be a string or null; skipping"
                ),
            );
            continue;
        };
        let lead = raw_text.trim();
        if lead.is_empty() {
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "capture.type_leads.{name} must not be empty; skipping"
                ),
            );
            continue;
        }
        if lead.chars().count() > 64 {
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "capture.type_leads.{name} must be at most 64 characters; skipping"
                ),
            );
            continue;
        }
        if lead
            .chars()
            .any(|ch| matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        {
            push_type_lead_warning(
                &mut config.warnings,
                format!("capture.type_leads.{name} must be one line; skipping"),
            );
            continue;
        }
        if lead.chars().any(char::is_control) {
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "capture.type_leads.{name} must not contain control characters; skipping"
                ),
            );
            continue;
        }
        if !is_plain_title_lead(lead) {
            push_type_lead_warning(
                &mut config.warnings,
                format!(
                    "capture.type_leads.{name} must read as plain title text; skipping"
                ),
            );
            continue;
        }
        config.leads.insert(
            key,
            TypeLead {
                name,
                text: lead.to_string(),
            },
        );
    }
    config
}

fn parse_type_accelerators_config(text: &str) -> TypeAcceleratorsConfig {
    let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(text) else {
        return TypeAcceleratorsConfig::default();
    };
    let Some(root) = root.as_mapping() else {
        return TypeAcceleratorsConfig::default();
    };
    let capture_key = serde_yaml::Value::String("capture".to_string());
    let Some(capture) = root
        .get(&capture_key)
        .and_then(serde_yaml::Value::as_mapping)
    else {
        return TypeAcceleratorsConfig::default();
    };
    let accelerators_key =
        serde_yaml::Value::String("type_accelerators".to_string());
    let Some(raw_accelerators) = capture.get(&accelerators_key) else {
        return TypeAcceleratorsConfig::default();
    };
    if raw_accelerators.is_null() {
        return TypeAcceleratorsConfig::default();
    }

    let mut config = TypeAcceleratorsConfig::default();
    let serde_yaml::Value::Mapping(raw_accelerators) = raw_accelerators else {
        push_type_accelerator_warning(
            &mut config.warnings,
            "capture.type_accelerators must be a mapping; ignoring all accelerators"
                .into(),
        );
        return config;
    };

    let mut entries = Vec::new();
    let mut names_by_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (raw_name, raw_letter) in raw_accelerators {
        let serde_yaml::Value::String(name) = raw_name else {
            let shown = render_scalar(raw_name);
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "capture.type_accelerators.<{shown}> must use a string type name; skipping"
                ),
            );
            continue;
        };
        let key = normalize_component(name);
        if key.is_empty() {
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "capture.type_accelerators.{name} must normalize to a non-empty type name; skipping"
                ),
            );
            continue;
        }
        if let Some(family) =
            crate::native::reserved_tags::reserved_type_family(name)
        {
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "capture.type_accelerators.{name} is reserved for {}; skipping",
                    family.short_label()
                ),
            );
            continue;
        }
        names_by_key
            .entry(key.clone())
            .or_default()
            .push(name.clone());
        entries.push((key, name.clone(), raw_letter));
    }

    let mut duplicated_names = BTreeMap::new();
    for (key, names) in names_by_key {
        if names.len() > 1 {
            let labels = names
                .iter()
                .map(|name| format!("capture.type_accelerators.{name}"))
                .collect::<Vec<_>>()
                .join(" and ");
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "{labels} normalize to the same type key {key:?}; skipping all"
                ),
            );
            duplicated_names.insert(key, ());
        }
    }

    let mut valid_entries = Vec::new();
    let mut letters_by_key: BTreeMap<char, Vec<String>> = BTreeMap::new();
    for (key, name, raw_letter) in entries {
        if duplicated_names.contains_key(&key) {
            continue;
        }
        if raw_letter.is_null() {
            valid_entries.push((key, name, None));
            continue;
        }
        let serde_yaml::Value::String(raw_letter) = raw_letter else {
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "capture.type_accelerators.{name} must be one ASCII letter or null; skipping"
                ),
            );
            continue;
        };
        let bytes = raw_letter.as_bytes();
        if bytes.len() != 1 || !bytes[0].is_ascii_alphabetic() {
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "capture.type_accelerators.{name} must be one ASCII letter or null; skipping"
                ),
            );
            continue;
        }
        let letter = (bytes[0] as char).to_ascii_lowercase();
        let slug = selector_slug(&name).to_ascii_lowercase();
        if !slug.contains(letter) {
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "capture.type_accelerators.{name} letter {letter:?} must occur in the type name; skipping"
                ),
            );
            continue;
        }
        if clock_tags::is_reserved_prefix(&letter.to_string()) {
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "capture.type_accelerators.{name} letter {letter:?} can start a reserved clock tag; skipping"
                ),
            );
            continue;
        }
        letters_by_key.entry(letter).or_default().push(name.clone());
        valid_entries.push((key, name, Some(letter)));
    }

    let mut duplicated_letters = BTreeMap::new();
    for (letter, names) in letters_by_key {
        if names.len() > 1 {
            let labels = names
                .iter()
                .map(|name| format!("capture.type_accelerators.{name}"))
                .collect::<Vec<_>>()
                .join(" and ");
            push_type_accelerator_warning(
                &mut config.warnings,
                format!(
                    "{labels} claim the same letter {letter:?}; skipping all"
                ),
            );
            duplicated_letters.insert(letter, ());
        }
    }

    for (key, name, letter) in valid_entries {
        if letter.is_some_and(|letter| duplicated_letters.contains_key(&letter))
        {
            continue;
        }
        config
            .accelerators
            .insert(key, TypeAccelerator { name, letter });
    }
    config
}

fn is_plain_title_lead(text: &str) -> bool {
    [
        (format!("#bob-lead-probe {text}"), text.to_string()),
        (format!("#bob-lead-probe {text} x"), format!("{text} x")),
    ]
    .into_iter()
    .all(|(probe, expected_body)| {
        let parsed = parse_for_editor(&probe);
        let [item] = parsed.items.as_slice() else {
            return false;
        };
        item.mode == EditorMode::Task
            && parsed.diagnostics.is_empty()
            && item.diagnostics.is_empty()
            && item
                .spans
                .iter()
                .filter(|span| span.kind == SpanKind::TaskType)
                .count()
                == 1
            && item.body == expected_body
    })
}

fn push_type_lead_warning(warnings: &mut Vec<String>, warning: String) {
    if warnings.len() >= TYPE_LEAD_WARNING_LIMIT {
        return;
    }
    let bounded = warning
        .chars()
        .take(TYPE_LEAD_WARNING_CHARS)
        .collect::<String>();
    warnings.push(if warning.chars().count() > TYPE_LEAD_WARNING_CHARS {
        format!("{bounded}…")
    } else {
        bounded
    });
}

fn push_type_accelerator_warning(warnings: &mut Vec<String>, warning: String) {
    if warnings.len() >= TYPE_ACCELERATOR_WARNING_LIMIT {
        return;
    }
    let bounded = warning
        .chars()
        .take(TYPE_ACCELERATOR_WARNING_CHARS)
        .collect::<String>();
    warnings.push(
        if warning.chars().count() > TYPE_ACCELERATOR_WARNING_CHARS {
            format!("{bounded}…")
        } else {
            bounded
        },
    );
}

fn parse_clipboard_history_config(
    text: &str,
    path: &Path,
) -> Result<ClipboardHistoryConfig, super::ConfigError> {
    let config: super::RawConfig =
        serde_yaml::from_str(text).map_err(|error| {
            super::ConfigError::Invalid(format!(
                "parse {}: {error}",
                path.display()
            ))
        })?;
    let path_display = path.display();
    let defaults = ClipboardHistoryConfig::default();

    let Some(capture) = config.capture else {
        return Ok(defaults);
    };
    if capture.is_null() {
        return Ok(defaults);
    }
    let serde_yaml::Value::Mapping(ref mapping) = capture else {
        return Err(super::ConfigError::Invalid(format!(
            "capture in {path_display} must be a mapping"
        )));
    };

    let raw_setting = mapping
        .get(serde_yaml::Value::String("clipboard_history".to_string()))
        .cloned();
    let setting_configured =
        raw_setting.as_ref().is_some_and(|value| !value.is_null());
    let setting = match raw_setting {
        None => ClipboardHistorySetting::Auto,
        Some(value) if value.is_null() => ClipboardHistorySetting::Auto,
        Some(serde_yaml::Value::String(text)) => match text.as_str() {
            "auto" => ClipboardHistorySetting::Auto,
            "alfred" => ClipboardHistorySetting::Alfred,
            "clipy" => ClipboardHistorySetting::Clipy,
            "command" => ClipboardHistorySetting::Command,
            "off" => ClipboardHistorySetting::Off,
            _ => {
                return Err(super::ConfigError::Invalid(format!(
                    "capture.clipboard_history in {path_display} must be one of auto, alfred, clipy, command, off; got {text:?}"
                )));
            }
        },
        Some(value) => {
            return Err(super::ConfigError::Invalid(format!(
                "capture.clipboard_history in {path_display} must be one of auto, alfred, clipy, command, off; got {}",
                render_scalar(&value)
            )));
        }
    };

    // The command list is ignored under any other value.
    if setting != ClipboardHistorySetting::Command {
        return Ok(ClipboardHistoryConfig {
            setting,
            setting_configured,
            command: Vec::new(),
        });
    }
    let Some(value) = mapping
        .get(serde_yaml::Value::String(
            "clipboard_history_command".to_string(),
        ))
        .cloned()
    else {
        return Err(super::ConfigError::Invalid(format!(
            "capture.clipboard_history is `command` in {path_display} but capture.clipboard_history_command is missing; set it to a non-empty YAML list of non-empty argv strings"
        )));
    };
    let serde_yaml::Value::Sequence(items) = value else {
        return Err(super::ConfigError::Invalid(format!(
            "capture.clipboard_history_command in {path_display} must be a non-empty YAML list of non-empty argv strings"
        )));
    };
    if items.is_empty() {
        return Err(super::ConfigError::Invalid(format!(
            "capture.clipboard_history_command in {path_display} must be a non-empty YAML list of non-empty argv strings"
        )));
    }
    let mut command = Vec::with_capacity(items.len());
    for item in items {
        let serde_yaml::Value::String(arg) = item else {
            return Err(super::ConfigError::Invalid(format!(
                "capture.clipboard_history_command in {path_display} must be a non-empty YAML list of non-empty argv strings"
            )));
        };
        if arg.is_empty() {
            return Err(super::ConfigError::Invalid(format!(
                "capture.clipboard_history_command in {path_display} must be a non-empty YAML list of non-empty argv strings"
            )));
        }
        command.push(arg);
    }
    Ok(ClipboardHistoryConfig {
        setting,
        setting_configured,
        command,
    })
}

fn render_scalar(value: &serde_yaml::Value) -> String {
    match value {
        serde_yaml::Value::String(text) => format!("{text:?}"),
        serde_yaml::Value::Number(number) => number.to_string(),
        serde_yaml::Value::Bool(flag) => flag.to_string(),
        serde_yaml::Value::Null => "null".to_string(),
        serde_yaml::Value::Sequence(_) => "sequence".to_string(),
        serde_yaml::Value::Mapping(_) => "mapping".to_string(),
        serde_yaml::Value::Tagged(tagged) => {
            format!("tagged {}", tagged.tag)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn parse(text: &str) -> Result<CaptureConfig, super::super::ConfigError> {
        parse_capture_config(text, Path::new("test-config.yml"))
    }

    fn parse_leads(text: &str) -> TypeLeadsConfig {
        parse_type_leads_config(text)
    }

    fn parse_accelerators(text: &str) -> TypeAcceleratorsConfig {
        parse_type_accelerators_config(text)
    }

    fn parse_route_scopes(text: &str) -> RouteScopesConfig {
        parse_route_scopes_config(text)
    }

    #[test]
    fn missing_capture_block_uses_default() {
        assert_eq!(
            parse("properties: []\n")
                .expect("parse")
                .max_saved_templates,
            36
        );
    }

    #[test]
    fn rejects_out_of_range_and_non_integer() {
        assert!(parse("capture:\n  max_saved_templates: 37\n").is_err());
        assert!(parse("capture:\n  max_saved_templates: -1\n").is_err());
        assert!(parse("capture:\n  max_saved_templates: many\n").is_err());
    }

    #[test]
    fn accepts_zero_through_cap() {
        assert_eq!(
            parse("capture:\n  max_saved_templates: 0\n")
                .expect("parse")
                .max_saved_templates,
            0
        );
        assert_eq!(
            parse("capture:\n  max_saved_templates: 36\n")
                .expect("parse")
                .max_saved_templates,
            36
        );
    }

    fn parse_history(
        text: &str,
    ) -> Result<ClipboardHistoryConfig, super::super::ConfigError> {
        parse_clipboard_history_config(text, Path::new("test-config.yml"))
    }

    #[test]
    fn clipboard_history_defaults_to_auto() {
        for text in [
            "properties: []\n",
            "capture:\n",
            "capture: null\n",
            "capture:\n  max_saved_templates: 10\n",
            "capture:\n  clipboard_history: null\n",
        ] {
            let config = parse_history(text).expect("parse");
            assert_eq!(config.setting, ClipboardHistorySetting::Auto);
            assert!(config.command.is_empty(), "{text:?}");
        }
    }

    #[test]
    fn clipboard_history_accepts_every_setting() {
        for (text, setting) in [
            ("auto", ClipboardHistorySetting::Auto),
            ("alfred", ClipboardHistorySetting::Alfred),
            ("clipy", ClipboardHistorySetting::Clipy),
            ("off", ClipboardHistorySetting::Off),
        ] {
            let config = parse_history(&format!(
                "capture:\n  clipboard_history: {text}\n"
            ))
            .expect("parse");
            assert_eq!(config.setting, setting, "{text}");
        }
        let config = parse_history(
            "capture:\n  clipboard_history: command\n  clipboard_history_command:\n    - hist\n    - --flag\n",
        )
        .expect("parse");
        assert_eq!(config.setting, ClipboardHistorySetting::Command);
        assert_eq!(config.command, ["hist", "--flag"]);
    }

    #[test]
    fn clipboard_history_rejects_invalid_scalars() {
        for text in [
            "capture:\n  clipboard_history: spotlight\n",
            "capture:\n  clipboard_history: 3\n",
            "capture:\n  clipboard_history: true\n",
            "capture:\n  clipboard_history:\n    - alfred\n",
        ] {
            let error = parse_history(text).expect_err("invalid setting");
            assert!(
                error.to_string().contains("capture.clipboard_history"),
                "{error:?}"
            );
        }
    }

    #[test]
    fn clipboard_history_command_requires_a_nonempty_argv_list() {
        for text in [
            "capture:\n  clipboard_history: command\n",
            "capture:\n  clipboard_history: command\n  clipboard_history_command: hist\n",
            "capture:\n  clipboard_history: command\n  clipboard_history_command: []\n",
            "capture:\n  clipboard_history: command\n  clipboard_history_command:\n    - hist\n    - ''\n",
            "capture:\n  clipboard_history: command\n  clipboard_history_command:\n    - 3\n",
        ] {
            let error = parse_history(text).expect_err("invalid command");
            assert!(
                error
                    .to_string()
                    .contains("capture.clipboard_history_command"),
                "{error:?}"
            );
        }
    }

    #[test]
    fn clipboard_command_list_is_ignored_under_other_values() {
        let config = parse_history(
            "capture:\n  clipboard_history: alfred\n  clipboard_history_command:\n    - hist\n",
        )
        .expect("parse");
        assert_eq!(config.setting, ClipboardHistorySetting::Alfred);
        assert!(config.command.is_empty());
        // Even a malformed list is ignored when the setting is not `command`.
        let config = parse_history(
            "capture:\n  clipboard_history: alfred\n  clipboard_history_command: []\n",
        )
        .expect("parse");
        assert_eq!(config.setting, ClipboardHistorySetting::Alfred);
    }

    #[test]
    fn clipboard_keys_load_independently_of_max_saved_templates() {
        // A bad shelf cap still leaves the clipboard keys readable.
        assert!(parse("capture:\n  max_saved_templates: 99\n").is_err());
        let config = parse_history(
            "capture:\n  max_saved_templates: 99\n  clipboard_history: alfred\n",
        )
        .expect("clipboard keys load despite a bad cap");
        assert_eq!(config.setting, ClipboardHistorySetting::Alfred);
        // A bad clipboard value still leaves the shelf cap readable, with
        // its established error text unchanged.
        let error = parse_history("capture:\n  clipboard_history: spotlight\n")
            .expect_err("bad clipboard setting");
        assert!(error.to_string().contains("capture.clipboard_history"));
        assert_eq!(
            parse(
                "capture:\n  max_saved_templates: 12\n  clipboard_history: spotlight\n"
            )
            .expect("shelf cap loads despite a bad clipboard value")
            .max_saved_templates,
            12
        );
    }

    #[test]
    fn type_leads_missing_null_and_empty_maps_are_silent() {
        for text in [
            "properties: []\n",
            "capture: null\n",
            "capture: {}\n",
            "capture:\n  type_leads: null\n",
            "capture:\n  type_leads: {}\n",
            "capture:\n  type_leads: [FIX]\n",
        ] {
            let config = parse_leads(text);
            if text.contains("[FIX]") {
                assert!(config.leads.is_empty());
                assert_eq!(config.warnings.len(), 1);
                assert!(config.warnings[0].contains("capture.type_leads"));
            } else {
                assert!(config.leads.is_empty(), "{text}");
                assert!(config.warnings.is_empty(), "{text}");
            }
        }
        let malformed = parse_leads("capture:\n  type_leads: [\n");
        assert!(malformed.leads.is_empty());
        assert!(malformed.warnings.is_empty());
    }

    #[test]
    fn type_leads_validate_values_and_parser_probes_per_entry() {
        // NOTE: no backslash-newline continuations below: a `\` at the end
        // of a line strips the following line's indentation, which would
        // un-nest `type_leads` out of `capture:`.
        let config = parse_leads(&format!(
            r#"capture:
  type_leads:
    TRIM: '  Repair the hinge  '
    SKIP: null
    NUMBER: 7
    EMPTY: '   '
    MULTI: |
      two
      lines
    LONG: "{}"
    CONTROL: "two\twords"
    AT: '@home'
    TILDE: '~x'
    FIELD: 'x='
    TEMPLATE: '%t'
    CLOCK: '#now'
"#,
            "x".repeat(65)
        ));
        assert_eq!(config.leads.len(), 1);
        assert_eq!(config.leads["trim"].name, "TRIM");
        assert_eq!(config.leads["trim"].text, "Repair the hinge");
        assert_eq!(config.warnings.len(), 10);
        for name in [
            "NUMBER", "EMPTY", "MULTI", "LONG", "CONTROL", "AT", "TILDE",
            "FIELD", "TEMPLATE", "CLOCK",
        ] {
            assert!(
                config.warnings.iter().any(|warning| warning
                    .contains(&format!("capture.type_leads.{name}"))),
                "missing warning for {name}: {:?}",
                config.warnings
            );
        }
    }

    #[test]
    fn type_leads_reject_reserved_and_duplicate_normalized_keys() {
        let config = parse_leads(
            "capture:\n  type_leads:\n    OFF: Away\n    FIX: Repair\n    fix: Fix\n",
        );
        assert!(config.leads.is_empty());
        assert_eq!(config.warnings.len(), 2);
        assert!(config.warnings.iter().any(|warning| {
            warning.contains("capture.type_leads.OFF")
                && warning.contains("reserved")
        }));
        let duplicate = config
            .warnings
            .iter()
            .find(|warning| warning.contains("normalize to the same type key"))
            .expect("duplicate warning");
        assert!(duplicate.contains("capture.type_leads.FIX"));
        assert!(duplicate.contains("capture.type_leads.fix"));
    }

    #[test]
    fn type_leads_accept_multibyte_text_and_reject_non_string_keys() {
        let config = parse_leads(
            "capture:\n  type_leads:\n    REPAIR: 'Réparer'\n    42: Nope\n",
        );
        assert_eq!(config.leads["repair"].text, "Réparer");
        assert!(config.warnings.iter().any(|warning| {
            warning.contains("capture.type_leads.<42>")
                && warning.contains("string type name")
        }));
    }

    #[test]
    fn type_accelerators_accept_valid_letters_and_null() {
        let config = parse_accelerators(
            "capture:\n  type_accelerators:\n    CHORE: C\n    CLEAN: l\n    FIX: null\n",
        );
        assert_eq!(config.accelerators.len(), 3);
        assert_eq!(config.accelerators["chore"].letter, Some('c'));
        assert_eq!(config.accelerators["clean"].letter, Some('l'));
        assert_eq!(config.accelerators["fix"].letter, None);
        assert!(config.warnings.is_empty());
    }

    #[test]
    fn type_accelerators_reject_invalid_values_names_and_reserved_letters() {
        let config = parse_accelerators(
            "capture:\n  type_accelerators:\n    NUMBER: 7\n    TWO: ab\n    DIGIT: '4'\n    WRONG: z\n    JOURNAL: o\n    OFF: f\n    42: x\n",
        );
        assert!(config.accelerators.is_empty());
        for name in ["NUMBER", "TWO", "DIGIT", "WRONG", "JOURNAL", "OFF"] {
            assert!(
                config.warnings.iter().any(|warning| {
                    warning
                        .contains(&format!("capture.type_accelerators.{name}"))
                }),
                "missing warning for {name}: {:?}",
                config.warnings
            );
        }
        assert!(config.warnings.iter().any(|warning| {
            warning.contains("capture.type_accelerators.<42>")
        }));
        assert!(config.warnings.iter().any(|warning| {
            warning.contains("JOURNAL") && warning.contains("clock tag")
        }));
    }

    #[test]
    fn type_accelerators_skip_duplicate_letters_and_normalized_names() {
        let config = parse_accelerators(
            "capture:\n  type_accelerators:\n    CHORE: c\n    CLEAN: C\n    FIX: f\n    fix: x\n",
        );
        assert!(config.accelerators.is_empty());
        assert!(config.warnings.iter().any(|warning| {
            warning.contains("CHORE")
                && warning.contains("CLEAN")
                && warning.contains("same letter")
        }));
        assert!(config.warnings.iter().any(|warning| {
            warning.contains("FIX")
                && warning.contains("fix")
                && warning.contains("same type key")
        }));
    }

    #[test]
    fn type_accelerator_warnings_are_bounded() {
        let entries = (0..40)
            .map(|index| format!("    TYPE{index}: not-a-letter"))
            .collect::<Vec<_>>()
            .join("\n");
        let config = parse_accelerators(&format!(
            "capture:\n  type_accelerators:\n{entries}\n"
        ));
        assert_eq!(config.warnings.len(), TYPE_ACCELERATOR_WARNING_LIMIT);
        assert!(config
            .warnings
            .iter()
            .all(|warning| warning.chars().count()
                <= TYPE_ACCELERATOR_WARNING_CHARS));
    }

    #[test]
    fn route_scopes_accept_integer_and_quoted_digit_keys() {
        let config = parse_route_scopes(
            "capture:\n  route_scopes:\n    1: album\n    \"2\": notebook\n    3: prose\n  route_scope_expand: unique\n",
        );
        assert_eq!(config.scopes.get(&'1'), Some(&RouteScopeKind::Album));
        assert_eq!(config.scopes.get(&'2'), Some(&RouteScopeKind::Notebook));
        assert_eq!(config.scopes.get(&'3'), Some(&RouteScopeKind::Prose));
        assert!(config.expand_unique);
        assert!(config.warnings.is_empty());
    }

    #[test]
    fn route_scope_config_warns_and_skips_bad_entries_independently() {
        let config = parse_route_scopes(
            "capture:\n  route_scopes:\n    1: album\n    0: album\n    10: prose\n    2: task\n    3: [notebook]\n  route_scope_expand: sometimes\n  max_saved_templates: 9\n",
        );
        assert_eq!(config.scopes.get(&'1'), Some(&RouteScopeKind::Album));
        assert_eq!(config.scopes.len(), 1);
        assert!(!config.expand_unique);
        assert_eq!(config.warnings.len(), 5);
        assert!(config
            .warnings
            .iter()
            .all(|warning| warning.contains("capture.route")));
    }

    #[test]
    fn route_scopes_accept_the_four_task_home_kinds() {
        let config = parse_route_scopes(
            "capture:\n  route_scopes:\n    4: leaf\n    \"5\": root\n    6: project\n    7: area\n    8: area\n",
        );
        assert_eq!(config.scopes.get(&'4'), Some(&RouteScopeKind::Leaf));
        assert_eq!(config.scopes.get(&'5'), Some(&RouteScopeKind::Root));
        assert_eq!(config.scopes.get(&'6'), Some(&RouteScopeKind::Project));
        assert_eq!(config.scopes.get(&'7'), Some(&RouteScopeKind::Area));
        assert_eq!(config.scopes.get(&'8'), Some(&RouteScopeKind::Area));
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);

        let config =
            parse_route_scopes("capture:\n  route_scopes:\n    4: leaves\n");
        assert!(config.scopes.is_empty());
        assert_eq!(
            config.warnings,
            ["capture.route_scopes.4 must be album, notebook, prose, leaf, root, project, or area; skipping"]
        );
    }

    #[test]
    fn duplicate_equivalent_scope_keys_skip_both_entries() {
        let config = parse_route_scopes(
            "capture:\n  route_scopes:\n    1: album\n    \"1\": prose\n",
        );
        assert!(config.scopes.is_empty());
        assert_eq!(config.warnings.len(), 1);
        assert!(config.warnings[0].contains("same digit 1"));
    }

    #[test]
    fn route_scope_settings_are_independent_and_unset_is_off() {
        for text in [
            "properties: []\n",
            "capture:\n",
            "capture:\n  route_scopes: null\n  route_scope_expand: null\n",
        ] {
            let config = parse_route_scopes(text);
            assert!(config.scopes.is_empty(), "{text:?}");
            assert!(!config.expand_unique, "{text:?}");
            assert!(config.warnings.is_empty(), "{text:?}");
        }
        let config = parse_route_scopes(
            "capture:\n  route_scopes: [bad]\n  route_scope_expand: unique\n",
        );
        assert!(config.scopes.is_empty());
        assert!(config.expand_unique);
        assert_eq!(config.warnings.len(), 1);
    }

    #[test]
    fn type_leads_are_independent_of_other_capture_and_vocabulary_settings() {
        let text = "types: {FIX: red}\ncapture:\n  type_leads:\n    FIX: Fix\n  max_saved_templates: 99\n  clipboard_history: spotlight\n";
        assert_eq!(parse_leads(text).leads["fix"].text, "Fix");
        assert!(parse(text).is_err());
        assert!(parse_history(text).is_err());

        let other_settings = "capture:\n  type_leads: []\n  max_saved_templates: 12\n  clipboard_history: alfred\n";
        assert_eq!(parse(other_settings).unwrap().max_saved_templates, 12);
        assert_eq!(
            parse_history(other_settings).unwrap().setting,
            ClipboardHistorySetting::Alfred
        );

        let invalid_leads = "types: {FIX: red}\ncapture:\n  type_leads: []\n";
        assert!(super::super::themes::parse_themes_config(
            invalid_leads,
            Path::new("test-config.yml")
        )
        .unwrap()
        .is_some());
    }

    fn parse_copy(text: &str) -> CopyTemplateConfig {
        parse_copy_template_config(text)
    }

    #[test]
    fn copy_template_missing_or_null_is_unset() {
        for text in [
            "properties: []\n",
            "capture:\n",
            "capture: null\n",
            "capture:\n  max_saved_templates: 10\n",
            "capture:\n  copy_template: null\n",
        ] {
            assert_eq!(parse_copy(text), CopyTemplateConfig::Unset, "{text:?}");
        }
    }

    #[test]
    fn copy_template_accepts_a_string() {
        assert_eq!(
            parse_copy(
                "capture:\n  copy_template: \"the ^{block_id} task in the {path} file\"\n"
            ),
            CopyTemplateConfig::Template(
                "the ^{block_id} task in the {path} file".to_string()
            )
        );
    }

    #[test]
    fn copy_template_rejects_empty_and_non_string_without_poisoning_siblings() {
        let empty = "capture:\n  copy_template: \"\"\n  max_saved_templates: 12\n  clipboard_history: alfred\n";
        assert_eq!(
            parse_copy(empty),
            CopyTemplateConfig::Invalid("must not be empty".to_string())
        );
        assert_eq!(parse(empty).unwrap().max_saved_templates, 12);
        assert_eq!(
            parse_history(empty).unwrap().setting,
            ClipboardHistorySetting::Alfred
        );

        let number = "capture:\n  copy_template: 3\n  max_saved_templates: 8\n";
        match parse_copy(number) {
            CopyTemplateConfig::Invalid(reason) => {
                assert!(reason.contains("must be a string"), "{reason}");
            }
            other => panic!("expected invalid, got {other:?}"),
        }
        assert_eq!(parse(number).unwrap().max_saved_templates, 8);

        let bad_sibling = "capture:\n  copy_template: \"the ^{block_id} task\"\n  max_saved_templates: 99\n  clipboard_history: spotlight\n";
        assert_eq!(
            parse_copy(bad_sibling),
            CopyTemplateConfig::Template("the ^{block_id} task".to_string())
        );
        assert!(parse(bad_sibling).is_err());
        assert!(parse_history(bad_sibling).is_err());
    }

    fn parse_tags(text: &str) -> TaskTagsConfig {
        parse_task_tags_config(text, Path::new("/tmp/bob-config.yml"))
    }

    fn names(config: &TaskTagsConfig) -> Vec<(&str, bool)> {
        config
            .catalog
            .entries()
            .iter()
            .map(|entry| (entry.name.as_str(), entry.listed))
            .collect()
    }

    fn has_warning(config: &TaskTagsConfig, needles: &[&str]) -> bool {
        config.warnings.iter().any(|warning| {
            needles.iter().all(|needle| warning.contains(needle))
        })
    }

    #[test]
    fn task_tags_absent_null_and_unparseable_keep_the_builtin_catalog() {
        for text in [
            "",
            "capture:\n  max_saved_templates: 4\n",
            "capture:\n  tags:\n",
            "capture:\n  tags: null\n",
            "capture: [\n",
            "types:\n  code: blue\n",
        ] {
            let config = parse_tags(text);
            assert_eq!(config.catalog, TaskTagCatalog::builtin(), "{text}");
            assert!(
                config.warnings.is_empty(),
                "{text}: {:?}",
                config.warnings
            );
        }
        assert_eq!(
            TaskTagsConfig::default().catalog,
            TaskTagCatalog::builtin()
        );
    }

    #[test]
    fn task_tags_that_are_not_a_list_warn_and_keep_the_builtin_catalog() {
        let config = parse_tags("capture:\n  tags:\n    hide: true\n");
        assert_eq!(config.catalog, TaskTagCatalog::builtin());
        assert_eq!(
            config.warnings,
            ["capture.tags must be a list of tags; using the built-in tags"]
        );
    }

    #[test]
    fn task_tags_list_is_authoritative_and_unlisted_builtins_still_parse() {
        let config = parse_tags(concat!(
            "capture:\n",
            "  tags:\n",
            "    - hide\n",
            "    - tag: waiting\n",
            "      description: '  Waiting on someone else  '\n",
            "      accelerator: W\n",
            "    - \"on\"\n",
            "    - area/sub-tag\n",
        ));
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        assert_eq!(
            names(&config),
            [
                ("hide", true),
                ("waiting", true),
                ("on", true),
                ("area/sub-tag", true),
                ("agent", false),
                ("off", false),
            ]
        );
        let catalog = &config.catalog;
        let waiting = catalog.lookup("WAITING").expect("personal tag");
        assert_eq!(waiting.tag, "#waiting");
        assert_eq!(waiting.description, "Waiting on someone else");
        assert_eq!(waiting.accelerator, Some('w'));
        assert_eq!(waiting.origin, task_tags::TaskTagOrigin::Config);
        assert_eq!((waiting.group, waiting.hue), (None, None));
        let nested = catalog.lookup("area/sub-tag").expect("nested tag");
        assert_eq!(nested.description, "");
        // Authoritative accelerators: an unlisted `agent` loses its `a`.
        let agent = catalog.lookup("agent").expect("reserved");
        assert_eq!(agent.accelerator, None);
        assert_eq!(agent.origin, task_tags::TaskTagOrigin::Builtin);
        let builtin = TaskTagCatalog::builtin();
        for name in ["hide", "on", "off"] {
            let entry = catalog.lookup(name).expect(name);
            let seeded = builtin.lookup(name).expect(name);
            assert_eq!(entry.description, seeded.description, "{name}");
            assert_eq!((entry.group, entry.hue), (seeded.group, seeded.hue));
            assert_eq!(entry.origin, task_tags::TaskTagOrigin::Builtin);
        }
    }

    #[test]
    fn task_tags_seed_list_matches_the_builtin_catalog() {
        // The managed current catalog seed and the key-absent
        // default agree entry for entry.
        let config = parse_tags(concat!(
            "capture:\n",
            "  tags:\n",
            "    - tag: agent\n",
            "      accelerator: a\n",
            "    - \"off\"\n",
            "    - \"on\"\n",
            "    - hide\n",
        ));
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        assert_eq!(config.catalog, TaskTagCatalog::builtin());
    }

    #[test]
    fn task_tags_builtins_keep_bob_spelling_and_take_configured_copy() {
        let config = parse_tags(concat!(
            "capture:\n",
            "  tags:\n",
            "    - tag: AGENT\n",
            "      description: Hand it off\n",
            "      accelerator: g\n",
            "    - Hide\n",
            "    - Waiting\n",
        ));
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        let agent = config.catalog.lookup("agent").expect("agent");
        assert_eq!(
            (agent.name.as_str(), agent.tag.as_str()),
            ("agent", "#agent")
        );
        assert_eq!(agent.description, "Hand it off");
        assert_eq!(agent.accelerator, Some('g'));
        assert_eq!(
            config
                .catalog
                .lookup("hide")
                .map(|entry| entry.tag.as_str()),
            Some("#hide")
        );
        // A personal tag keeps its configured spelling.
        assert_eq!(
            config
                .catalog
                .lookup("waiting")
                .map(|entry| entry.tag.as_str()),
            Some("#Waiting")
        );
    }

    #[test]
    fn task_tags_empty_list_lists_nothing_but_keeps_reserved_builtins() {
        let config = parse_tags("capture:\n  tags: []\n");
        assert!(config.warnings.is_empty());
        assert_eq!(
            names(&config),
            [("agent", false), ("off", false), ("on", false),]
        );
        assert_eq!(config.catalog.lookup("hide"), None);
    }

    #[test]
    fn task_tags_skip_bad_owned_duplicate_and_shapeless_entries() {
        let config = parse_tags(concat!(
            "capture:\n",
            "  tags:\n",
            "    - waiting\n",
            "    - \"#hide\"\n",
            "    - two words\n",
            "    - \"123\"\n",
            "    - a//b\n",
            "    - ref\n",
            "    - offclock\n",
            "    - WAITING\n",
            "    - 42\n",
            "    - [nested]\n",
            "    - description: no tag\n",
            "    - tag: 7\n",
        ));
        assert_eq!(names(&config)[0], ("waiting", true));
        assert_eq!(
            config
                .catalog
                .entries()
                .iter()
                .filter(|entry| entry.listed)
                .count(),
            1
        );
        assert!(has_warning(
            &config,
            &["entry 2", "\"#hide\"", "must omit the leading `#`"]
        ));
        for (position, name) in [(3, "two words"), (4, "123"), (5, "a//b")] {
            assert!(
                has_warning(
                    &config,
                    &[&format!("entry {position} "), name, "is not a tag name"]
                ),
                "{name}: {:?}",
                config.warnings
            );
        }
        assert!(has_warning(
            &config,
            &["entry 6 (`ref`)", "Bob's own tag", "reference tasks"]
        ));
        assert!(has_warning(
            &config,
            &["entry 7 (`offclock`)", "deprecated spelling of `#off`"]
        ));
        assert!(has_warning(
            &config,
            &["entry 8 (`WAITING`) repeats entry 1 (`waiting`)"]
        ));
        assert!(has_warning(&config, &["entry 9 ", "got 42"]));
        assert!(has_warning(&config, &["entry 10 ", "got sequence"]));
        assert!(has_warning(&config, &["entry 11 needs a `tag` name"]));
        assert!(has_warning(&config, &["entry 12 needs a `tag` name"]));
        assert_eq!(config.warnings.len(), 11, "{:?}", config.warnings);
    }

    #[test]
    fn task_tags_skip_retired_names_without_dropping_other_configured_tags() {
        let config = parse_tags(concat!(
            "capture:\n",
            "  tags:\n",
            "    - agent_plan\n",
            "    - AGENT_RESEARCH\n",
            "    - waiting\n",
        ));
        assert_eq!(
            names(&config),
            [
                ("waiting", true),
                ("agent", false),
                ("off", false),
                ("on", false)
            ]
        );
        assert_eq!(config.catalog.lookup("agent_plan"), None);
        assert_eq!(config.catalog.lookup("agent_research"), None);
        assert!(has_warning(
            &config,
            &["entry 1", "agent_plan", "retired agent request tag"]
        ));
        assert!(has_warning(
            &config,
            &["entry 2", "AGENT_RESEARCH", "retired agent request tag"]
        ));
    }

    #[test]
    fn task_tags_drop_bad_accelerators_and_descriptions_but_keep_the_tag() {
        let config = parse_tags(concat!(
            "capture:\n",
            "  tags:\n",
            "    - tag: waiting\n",
            "      accelerator: z\n",
            "    - tag: hide\n",
            "      accelerator: hi\n",
            "    - tag: errand\n",
            "      accelerator: 3\n",
            "    - tag: later\n",
            "      accelerator: null\n",
            "      description: null\n",
            "    - tag: review\n",
            "      description: \"two\\nlines\"\n",
            "    - tag: plan2\n",
            "      description: 5\n",
            "    - tag: soon\n",
            "      colour: red\n",
        ));
        for name in ["waiting", "hide", "errand", "later", "review", "soon"] {
            let entry = config.catalog.lookup(name).expect(name);
            assert!(entry.listed, "{name}");
            assert_eq!(entry.accelerator, None, "{name}");
        }
        assert_eq!(
            config
                .catalog
                .lookup("hide")
                .map(|entry| entry.description.as_str()),
            TaskTagCatalog::builtin_ref()
                .lookup("hide")
                .map(|entry| entry.description.as_str())
        );
        assert_eq!(
            config
                .catalog
                .lookup("review")
                .map(|entry| entry.description.as_str()),
            Some("")
        );
        for (position, name) in [(1, "waiting"), (2, "hide"), (3, "errand")] {
            assert!(has_warning(
                &config,
                &[
                    &format!("entry {position} (`{name}`) accelerator"),
                    "one ASCII letter of the tag name; ignoring it"
                ]
            ));
        }
        for (position, name) in [(5, "review"), (6, "plan2")] {
            assert!(has_warning(
                &config,
                &[&format!(
                    "entry {position} (`{name}`) description must be one line"
                )]
            ));
        }
        assert!(has_warning(
            &config,
            &["entry 7 (`soon`) has unknown key \"colour\"; ignoring it"]
        ));
        assert_eq!(config.warnings.len(), 6, "{:?}", config.warnings);

        let long = format!(
            "capture:\n  tags:\n    - tag: wordy\n      description: {}\n",
            "x".repeat(121)
        );
        let config = parse_tags(&long);
        assert_eq!(config.catalog.lookup("wordy").unwrap().description, "");
        assert_eq!(config.warnings.len(), 1);
    }

    #[test]
    fn task_tags_duplicate_accelerators_are_ignored_on_every_claimant() {
        let config = parse_tags(concat!(
            "capture:\n",
            "  tags:\n",
            "    - tag: agent\n",
            "      accelerator: a\n",
            "    - tag: waiting\n",
            "      accelerator: A\n",
            "    - tag: hide\n",
            "      accelerator: h\n",
        ));
        assert_eq!(config.catalog.lookup("agent").unwrap().accelerator, None);
        assert_eq!(config.catalog.lookup("waiting").unwrap().accelerator, None);
        assert_eq!(
            config.catalog.lookup("hide").unwrap().accelerator,
            Some('h')
        );
        assert_eq!(
            config.warnings,
            [
                "capture.tags entries 1 (`agent`) and 2 (`waiting`) claim the same accelerator 'a'; ignoring it on each"
            ]
        );
    }

    #[test]
    fn task_tags_that_name_a_configured_type_are_skipped_with_both_names() {
        let config = parse_tags(concat!(
            "types:\n",
            "  CODE: blue\n",
            "  deep work: aqua\n",
            "capture:\n",
            "  tags:\n",
            "    - code\n",
            "    - deep-work\n",
            "    - deep_work\n",
            "    - hide\n",
        ));
        assert_eq!(
            names(&config)
                .into_iter()
                .filter(|(_, listed)| *listed)
                .collect::<Vec<_>>(),
            [("deep_work", true), ("hide", true)]
        );
        assert!(has_warning(
            &config,
            &["entry 1 (`code`) names the task type `CODE` under `types:`"]
        ));
        assert!(has_warning(
            &config,
            &["entry 2 (`deep-work`) names the task type `deep work`"]
        ));
        assert_eq!(config.warnings.len(), 2, "{:?}", config.warnings);

        // An invalid `types:` block configures no types, so nothing collides.
        let config =
            parse_tags("types: [code]\ncapture:\n  tags:\n    - code\n");
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        assert!(config.catalog.lookup("code").is_some());
    }

    #[test]
    fn task_tags_warnings_are_bounded() {
        let mut text = "capture:\n  tags:\n".to_string();
        for index in 0..40 {
            text.push_str(&format!("    - ref{index}#\n"));
        }
        let config = parse_tags(&text);
        assert_eq!(config.warnings.len(), TASK_TAG_WARNING_LIMIT);
        let long =
            format!("capture:\n  tags:\n    - \"{}#\"\n", "x".repeat(400));
        let config = parse_tags(&long);
        assert_eq!(
            config.warnings[0].chars().count(),
            TASK_TAG_WARNING_CHARS + 1
        );
        assert!(config.warnings[0].ends_with('…'));
    }

    #[test]
    fn combined_loader_matches_the_independent_loaders() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing.yml");
        assert_eq!(
            load_route_scopes_and_task_tags(&missing),
            (
                load_route_scopes_config(&missing),
                load_task_tags_config(&missing)
            )
        );
        for text in [
            "capture:\n  route_scopes:\n    1: album\n    x: notebook\n  tags:\n    - waiting\n    - ref\n",
            "types:\n  code: blue\ncapture:\n  tags:\n    - code\n",
            "capture: [\n",
            "",
        ] {
            let path = dir.path().join("config.yml");
            std::fs::write(&path, text).expect("write config");
            let (scopes, tags) = load_route_scopes_and_task_tags(&path);
            assert_eq!(scopes, load_route_scopes_config(&path), "{text}");
            assert_eq!(tags, load_task_tags_config(&path), "{text}");
        }
    }

    #[test]
    fn load_task_tags_config_reads_the_file_independently() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = load_task_tags_config(&dir.path().join("missing.yml"));
        assert_eq!(missing.catalog, TaskTagCatalog::builtin());
        assert!(missing.warnings.is_empty());
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            "capture:\n  max_saved_templates: 99\n  route_scopes: nope\n  tags:\n    - waiting\n",
        )
        .expect("write config");
        let config = load_task_tags_config(&path);
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        assert!(config.catalog.lookup("waiting").is_some());
    }
}
