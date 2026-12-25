use std::path::Path;

use super::ConfigError;
use crate::native::task_fields::canonical_theme_name;

/// Today's plan budget configuration (`plan:` block).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanConfig {
    pub(crate) max_links: u32,
    pub(crate) max_next: u32,
    pub(crate) max_pending: u32,
    pub(crate) max_ready: u32,
    pub(crate) max_ready_per_note: u32,
    pub(crate) max_review: u32,
    pub(crate) link_unblocked: bool,
    pub(crate) keep_moving: bool,
    pub(crate) exempt: Vec<String>,
    pub(crate) inventory_labels: Vec<String>,
    /// Canonical reading-task type, or `None` when the rule is `off`.
    pub(crate) reading_theme: Option<String>,
    /// Last-resort inherited type for tasks without a more specific source.
    pub(crate) default_type: Option<String>,
    /// Canonical question type from the top-level `questions:` block, or
    /// `None` when questions are off. It travels with the other inputs of
    /// the effective-type rule, so every reader that can type a task also
    /// knows which type Pomodoro naming must keep.
    pub(crate) question_type: Option<String>,
    pub(crate) split_lane_sections: SplitLaneSections,
}

/// `plan.split_lane_sections`: whether Review, In Progress and Next tasks get
/// a section each. A bad value never fails the block, because readers that
/// fall back to defaults would then lose every other plan setting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum SplitLaneSections {
    /// Absent or null: each `Tasks` section keeps the layout it has.
    #[default]
    Unset,
    Set(bool),
    /// Not a boolean. The message names the key and the file. `bob plan`
    /// refuses it, and grouping warns and treats it as unset.
    Invalid(String),
}

impl Default for PlanConfig {
    fn default() -> Self {
        Self {
            max_links: 10,
            max_next: 15,
            max_pending: 10,
            max_ready: 100,
            max_ready_per_note: 5,
            max_review: 8,
            link_unblocked: true,
            keep_moving: true,
            exempt: vec!["PLAN".to_string()],
            inventory_labels: vec![
                "LATER".to_string(),
                "MISC".to_string(),
                "NEW FEATURES".to_string(),
                "SASE".to_string(),
            ],
            reading_theme: Some("READ".to_string()),
            default_type: None,
            question_type: None,
            split_lane_sections: SplitLaneSections::Unset,
        }
    }
}

impl PlanConfig {
    pub(crate) fn max_links(&self) -> u32 {
        self.max_links
    }

    pub(crate) fn max_next(&self) -> u32 {
        self.max_next
    }

    pub(crate) fn max_pending(&self) -> u32 {
        self.max_pending
    }

    pub(crate) fn max_ready(&self) -> u32 {
        self.max_ready
    }

    pub(crate) fn max_ready_per_note(&self) -> u32 {
        self.max_ready_per_note
    }

    pub(crate) fn max_review(&self) -> u32 {
        self.max_review
    }

    pub(crate) fn link_unblocked(&self) -> bool {
        self.link_unblocked
    }

    pub(crate) fn keep_moving(&self) -> bool {
        self.keep_moving
    }

    pub(crate) fn exempt(&self) -> &[String] {
        &self.exempt
    }

    pub(crate) fn inventory_labels(&self) -> &[String] {
        &self.inventory_labels
    }

    pub(crate) fn reading_theme(&self) -> Option<&str> {
        self.reading_theme.as_deref()
    }

    pub(crate) fn default_type(&self) -> Option<&str> {
        self.default_type.as_deref()
    }

    pub(crate) fn question_type(&self) -> Option<&str> {
        self.question_type.as_deref()
    }
}

/// The settings that decide how notes are grouped.
pub(crate) struct LaneSettings {
    pub(crate) split_lane_sections: SplitLaneSections,
    /// `agents.folder`, or `None` when the `agents` block is invalid.
    pub(crate) agents_folder: Option<String>,
}

#[derive(serde::Deserialize)]
struct RawLaneSettings {
    #[serde(default)]
    plan: Option<serde_yaml::Value>,
    #[serde(default)]
    agents: Option<serde_yaml::Value>,
}

/// These settings alone, so a mistake in another one does not change how
/// notes are grouped. A capture preview runs this on every keystroke, so it
/// parses the text once.
pub(crate) fn parse_lane_settings(text: &str, path: &Path) -> LaneSettings {
    match serde_yaml::from_str::<RawLaneSettings>(text) {
        Ok(config) => LaneSettings {
            split_lane_sections: split_lane_sections(
                config.plan.as_ref(),
                path,
            ),
            agents_folder: super::agents::agents_config(config.agents, path)
                .ok()
                .map(|agents| agents.folder),
        },
        Err(error) => LaneSettings {
            split_lane_sections: SplitLaneSections::Invalid(format!(
                "parse {}: {error}",
                path.display()
            )),
            agents_folder: None,
        },
    }
}

fn split_lane_sections(
    plan: Option<&serde_yaml::Value>,
    path: &Path,
) -> SplitLaneSections {
    match plan.and_then(|plan| plan.get("split_lane_sections")) {
        None | Some(serde_yaml::Value::Null) => SplitLaneSections::Unset,
        Some(serde_yaml::Value::Bool(split)) => SplitLaneSections::Set(*split),
        Some(other) => SplitLaneSections::Invalid(format!(
            "plan.split_lane_sections in {} must be a boolean; got {}",
            path.display(),
            render_scalar(other)
        )),
    }
}

pub(crate) fn load_plan_config(path: &Path) -> Result<PlanConfig, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PlanConfig::default());
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_plan_config(&text, path)
}

pub(crate) fn parse_plan_config(
    text: &str,
    path: &Path,
) -> Result<PlanConfig, ConfigError> {
    let config: super::RawConfig =
        serde_yaml::from_str(text).map_err(|error| {
            ConfigError::Invalid(format!("parse {}: {error}", path.display()))
        })?;
    let plan = config.plan;
    let path_display = path.display();
    let defaults = PlanConfig {
        question_type: super::questions::question_type_from_value(
            config.questions.as_ref(),
        ),
        ..PlanConfig::default()
    };

    let Some(plan) = plan else {
        return Ok(defaults);
    };
    if plan.is_null() {
        return Ok(defaults);
    }
    let serde_yaml::Value::Mapping(ref mapping) = plan else {
        return Err(ConfigError::Invalid(format!(
            "plan in {path_display} must be a mapping"
        )));
    };

    let get = |name: &str| {
        let key = serde_yaml::Value::String(name.to_string());
        mapping.get(&key).cloned()
    };

    let cap = |name: &str, value: Option<serde_yaml::Value>, fallback: u32| {
        let Some(value) = value else {
            return Ok(fallback);
        };
        if value.is_null() {
            return Ok(fallback);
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
                    return Err(ConfigError::Invalid(format!(
                        "plan.{name} in {path_display} must be an integer >= 1; got {value:?}"
                    )));
                }
            }
            _ => {
                return Err(ConfigError::Invalid(format!(
                    "plan.{name} in {path_display} must be an integer >= 1; got {}",
                    render_scalar(&value)
                )));
            }
        };
        if number < 1 {
            return Err(ConfigError::Invalid(format!(
                "plan.{name} in {path_display} must be an integer >= 1; got {number}"
            )));
        }
        u32::try_from(number).map_err(|_| {
            ConfigError::Invalid(format!(
                "plan.{name} in {path_display} must be an integer >= 1; got {number}"
            ))
        })
    };

    let capped_cap = |name: &str,
                      value: Option<serde_yaml::Value>,
                      fallback: u32| {
        let Some(value) = value else {
            return Ok(fallback);
        };
        if value.is_null() {
            return Ok(fallback);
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
                    return Err(ConfigError::Invalid(format!(
                            "plan.{name} in {path_display} must be an integer from 1 to 999; got {value:?}"
                        )));
                }
            }
            _ => {
                return Err(ConfigError::Invalid(format!(
                        "plan.{name} in {path_display} must be an integer from 1 to 999; got {}",
                        render_scalar(&value)
                    )));
            }
        };
        if !(1..=999).contains(&number) {
            return Err(ConfigError::Invalid(format!(
                    "plan.{name} in {path_display} must be an integer from 1 to 999; got {number}"
                )));
        }
        u32::try_from(number).map_err(|_| {
                ConfigError::Invalid(format!(
                    "plan.{name} in {path_display} must be an integer from 1 to 999; got {number}"
                ))
            })
    };

    // Successor linking kill switch (`docs/task-dependencies.md` §12.8):
    // boolean only; an invalid value fails the load and the caller falls
    // back to `true` through the existing warning paths.
    let link_unblocked_value = match get("link_unblocked") {
        None | Some(serde_yaml::Value::Null) => defaults.link_unblocked,
        Some(serde_yaml::Value::Bool(flag)) => flag,
        Some(other) => {
            return Err(ConfigError::Invalid(format!(
                "plan.link_unblocked in {path_display} must be a boolean; got {}",
                render_scalar(&other)
            )));
        }
    };
    // Keep-moving kill switch (`docs/task-dependencies.md` §12.15):
    // boolean only; an invalid value fails the load and the caller falls
    // back to `true` through the existing warning paths.
    let keep_moving_value = match get("keep_moving") {
        None | Some(serde_yaml::Value::Null) => defaults.keep_moving,
        Some(serde_yaml::Value::Bool(flag)) => flag,
        Some(other) => {
            return Err(ConfigError::Invalid(format!(
                "plan.keep_moving in {path_display} must be a boolean; got {}",
                render_scalar(&other)
            )));
        }
    };

    let strings = |name: &str, value: Option<serde_yaml::Value>| {
        let Some(value) = value else {
            return Ok(match name {
                "exempt" => defaults.exempt.clone(),
                _ => defaults.inventory_labels.clone(),
            });
        };
        if value.is_null() {
            return Ok(match name {
                "exempt" => defaults.exempt.clone(),
                _ => defaults.inventory_labels.clone(),
            });
        }
        let serde_yaml::Value::Sequence(items) = value else {
            return Err(ConfigError::Invalid(format!(
                "plan.{name} in {path_display} must hold non-empty strings"
            )));
        };
        items
            .into_iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| {
                        ConfigError::Invalid(format!(
                            "plan.{name} in {path_display} must hold non-empty strings"
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()
    };

    if get("reading_type").is_some() && get("reading_theme").is_some() {
        return Err(ConfigError::Invalid(format!(
            "plan.reading_type and plan.reading_theme in {path_display} cannot both be set"
        )));
    }
    let (reading_key, reading_value) = match get("reading_type") {
        Some(value) => ("reading_type", Some(value)),
        None => ("reading_theme", get("reading_theme")),
    };
    let reading_theme = parse_reading_type(reading_value, reading_key, path)?;
    let default_type = parse_default_type(get("default_type"), path)?;

    // Retired type-cap keys (`max_now`, `max_themes`, `strict`) stay
    // ignored like any other unknown key: bob never fails on them.
    Ok(PlanConfig {
        max_links: cap("max_links", get("max_links"), defaults.max_links)?,
        max_next: cap("max_next", get("max_next"), defaults.max_next)?,
        max_pending: cap(
            "max_pending",
            get("max_pending"),
            defaults.max_pending,
        )?,
        max_ready: cap("max_ready", get("max_ready"), defaults.max_ready)?,
        max_ready_per_note: capped_cap(
            "max_ready_per_note",
            get("max_ready_per_note"),
            defaults.max_ready_per_note,
        )?,
        max_review: cap("max_review", get("max_review"), defaults.max_review)?,
        link_unblocked: link_unblocked_value,
        keep_moving: keep_moving_value,
        exempt: strings("exempt", get("exempt"))?,
        inventory_labels: strings("inventory_labels", get("inventory_labels"))?,
        reading_theme,
        default_type,
        question_type: defaults.question_type,
        split_lane_sections: split_lane_sections(Some(&plan), path),
    })
}

fn parse_reading_type(
    value: Option<serde_yaml::Value>,
    key: &str,
    path: &Path,
) -> Result<Option<String>, ConfigError> {
    let path_display = path.display();
    match value {
        None => Ok(PlanConfig::default().reading_theme),
        Some(serde_yaml::Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.eq_ignore_ascii_case("off") {
                return Ok(None);
            }
            canonical_theme_name(trimmed).map(Some).ok_or_else(|| {
                ConfigError::Invalid(format!(
                    "plan.{key} in {path_display} must be a single task type name or off; got {text:?}"
                ))
            })
        }
        Some(other) => Err(ConfigError::Invalid(format!(
            "plan.{key} in {path_display} must be a single task type name or off; got {}",
            render_scalar(&other)
        ))),
    }
}

fn parse_default_type(
    value: Option<serde_yaml::Value>,
    path: &Path,
) -> Result<Option<String>, ConfigError> {
    let path_display = path.display();
    match value {
        None | Some(serde_yaml::Value::Null) => Ok(None),
        Some(serde_yaml::Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.eq_ignore_ascii_case("off") {
                return Ok(None);
            }
            canonical_theme_name(trimmed).map(Some).ok_or_else(|| {
                ConfigError::Invalid(format!(
                    "plan.default_type in {path_display} must be a single task type name, off, or null; got {text:?}"
                ))
            })
        }
        Some(other) => Err(ConfigError::Invalid(format!(
            "plan.default_type in {path_display} must be a single task type name, off, or null; got {}",
            render_scalar(&other)
        ))),
    }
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

    #[test]
    fn missing_plan_file_loads_defaults() {
        let config =
            load_plan_config(Path::new("/definitely/missing/config.yml"))
                .expect("missing file gives defaults");
        assert_eq!(config, PlanConfig::default());
        assert_eq!(config.max_links(), 10);
        assert_eq!(config.max_next(), 15);
        assert_eq!(config.max_pending(), 10);
        assert_eq!(config.max_ready(), 100);
        assert_eq!(config.max_ready_per_note(), 5);
        assert_eq!(config.max_review(), 8);
        assert_eq!(config.exempt(), ["PLAN"]);
        assert_eq!(
            config.inventory_labels(),
            ["LATER", "MISC", "NEW FEATURES", "SASE"]
        );
        assert_eq!(config.reading_theme(), Some("READ"));
    }

    #[test]
    fn absent_plan_block_loads_defaults() {
        let config = parse_plan_config(
            "properties: []\nunknown_top_level: ignored\n",
            Path::new("/config.yml"),
        )
        .expect("missing block gives defaults");
        assert_eq!(config, PlanConfig::default());
    }

    #[test]
    fn null_plan_block_loads_defaults() {
        let config = parse_plan_config("plan:\n", Path::new("/config.yml"))
            .expect("null block gives defaults");
        assert_eq!(config, PlanConfig::default());
    }

    #[test]
    fn parses_plan_overrides_and_ignores_unknown_keys() {
        let config = parse_plan_config(
            "unknown_top_level: ignored\n\
            plan:\n\
            \x20 max_links: 12\n\
            \x20 max_next: 20\n\
            \x20 max_pending: 7\n\
            \x20 max_ready: 42\n\
            \x20 max_ready_per_note: 3\n\
            \x20 max_review: 6\n\
            \x20 max_now: 99\n\
            \x20 exempt: [GTD, ADMIN]\n\
            \x20 inventory_labels: [LATER]\n\
            \x20 unknown_key: ignored\n",
            Path::new("/config.yml"),
        )
        .expect("valid plan block");
        assert_eq!(config.max_links(), 12);
        assert_eq!(config.max_next(), 20);
        assert_eq!(config.max_pending(), 7);
        assert_eq!(config.max_ready(), 42);
        assert_eq!(config.max_ready_per_note(), 3);
        assert_eq!(config.max_review(), 6);
        assert!(config.link_unblocked());
        assert_eq!(config.exempt(), ["GTD", "ADMIN"]);
        assert_eq!(config.inventory_labels(), ["LATER"]);
    }

    #[test]
    fn retired_type_cap_keys_load_cleanly() {
        let config = parse_plan_config(
            "plan:\n  max_themes: 0\n  strict: true\n",
            Path::new("/config.yml"),
        )
        .expect("retired type-cap keys stay ignored");
        assert_eq!(config, PlanConfig::default());
        let mistyped = parse_plan_config(
            "plan:\n  max_themes: many\n  strict: \"yes\"\n",
            Path::new("/config.yml"),
        )
        .expect("mistyped retired keys stay ignored");
        assert_eq!(mistyped, PlanConfig::default());
    }

    #[test]
    fn rejects_invalid_plan_values() {
        for text in [
            "plan:\n  max_links: -2\n",
            "plan:\n  max_next: 0\n",
            "plan:\n  max_pending: 0\n",
            "plan:\n  max_ready: 0\n",
            "plan:\n  max_ready: -1\n",
            "plan:\n  max_ready: 1.5\n",
            "plan:\n  max_ready: many\n",
            "plan:\n  max_ready: 4294967296\n",
            "plan:\n  max_ready_per_note: 0\n",
            "plan:\n  max_ready_per_note: 1000\n",
            "plan:\n  max_ready_per_note: -1\n",
            "plan:\n  max_ready_per_note: 1.5\n",
            "plan:\n  max_ready_per_note: many\n",
            "plan:\n  max_ready_per_note: 4294967296\n",
            "plan:\n  max_review: 0\n",
            "plan:\n  max_review: 1.5\n",
            "plan:\n  max_review: many\n",
            "plan:\n  link_unblocked: \"yes\"\n",
            "plan:\n  link_unblocked: 1\n",
            "plan:\n  keep_moving: \"yes\"\n",
            "plan:\n  keep_moving: 1\n",
            "plan:\n  exempt: GTD\n",
            "plan:\n  exempt: [GTD, '']\n",
            "plan:\n  exempt: [GTD, 7]\n",
            "plan:\n  inventory_labels: ['  ']\n",
            "plan:\n  inventory_labels: MISC\n",
            "plan:\n  reading_theme: BUILD + FIX\n",
            "plan:\n  reading_theme: 7\n",
            "plan:\n  reading_theme: []\n",
            "plan:\n  reading_theme: \"\"\n",
            "plan:\n  reading_theme: null\n",
            "plan: [1, 2]\n",
        ] {
            let error = parse_plan_config(text, Path::new("/config.yml"))
                .expect_err("invalid plan value must fail");
            assert!(
                matches!(error, ConfigError::Invalid(_)),
                "expected invalid config for {text:?}, got {error:?}"
            );
        }
    }

    #[test]
    fn link_unblocked_defaults_true_and_parses_false() {
        let defaulted = parse_plan_config(
            "plan:\n  max_links: 12\n",
            Path::new("/config.yml"),
        )
        .expect("absent link_unblocked");
        assert!(defaulted.link_unblocked());
        let nulled = parse_plan_config(
            "plan:\n  link_unblocked: null\n",
            Path::new("/config.yml"),
        )
        .expect("null link_unblocked");
        assert!(nulled.link_unblocked());
        let disabled = parse_plan_config(
            "plan:\n  link_unblocked: false\n",
            Path::new("/config.yml"),
        )
        .expect("explicit false");
        assert!(!disabled.link_unblocked());
    }

    #[test]
    fn keep_moving_defaults_true_and_parses_values() {
        let defaulted = parse_plan_config(
            "plan:\n  max_links: 12\n",
            Path::new("/config.yml"),
        )
        .expect("absent keep_moving");
        assert!(defaulted.keep_moving());
        let nulled = parse_plan_config(
            "plan:\n  keep_moving: null\n",
            Path::new("/config.yml"),
        )
        .expect("null keep_moving");
        assert!(nulled.keep_moving());
        let enabled = parse_plan_config(
            "plan:\n  keep_moving: true\n",
            Path::new("/config.yml"),
        )
        .expect("explicit true");
        assert!(enabled.keep_moving());
        let disabled = parse_plan_config(
            "plan:\n  keep_moving: false\n",
            Path::new("/config.yml"),
        )
        .expect("explicit false");
        assert!(!disabled.keep_moving());
    }

    #[test]
    fn max_ready_per_note_bounds_and_message() {
        for (text, expected) in [
            ("plan:\n  max_ready_per_note: 1\n", 1),
            ("plan:\n  max_ready_per_note: 5\n", 5),
            ("plan:\n  max_ready_per_note: 999\n", 999),
        ] {
            let config = parse_plan_config(text, Path::new("/config.yml"))
                .expect("boundary cap parses");
            assert_eq!(config.max_ready_per_note(), expected);
        }
        let error = parse_plan_config(
            "plan:\n  max_ready_per_note: 0\n",
            Path::new("/cfg.yml"),
        )
        .expect_err("0 is invalid");
        assert_eq!(
            error.message(),
            "plan.max_ready_per_note in /cfg.yml must be an integer from 1 to 999; got 0"
        );
    }

    #[test]
    fn absent_max_ready_per_note_falls_back_to_default() {
        let config = parse_plan_config(
            "plan:\n  max_ready: 42\n",
            Path::new("/config.yml"),
        )
        .expect("absent per-note cap");
        assert_eq!(config.max_ready_per_note(), 5);
        let nulled = parse_plan_config(
            "plan:\n  max_ready_per_note: null\n",
            Path::new("/config.yml"),
        )
        .expect("null per-note cap");
        assert_eq!(nulled.max_ready_per_note(), 5);
    }

    #[test]
    fn reading_theme_defaults_off_and_parses_names() {
        let defaulted = parse_plan_config(
            "plan:\n  max_links: 12\n",
            Path::new("/config.yml"),
        )
        .expect("absent reading_theme");
        assert_eq!(defaulted.reading_theme(), Some("READ"));
        let padded_off = parse_plan_config(
            "plan:\n  reading_theme: \" off \"\n",
            Path::new("/config.yml"),
        )
        .expect("padded off reading_theme");
        assert_eq!(padded_off.reading_theme(), None);
        let off = parse_plan_config(
            "plan:\n  reading_theme: off\n",
            Path::new("/config.yml"),
        )
        .expect("off reading_theme");
        assert_eq!(off.reading_theme(), None);
        let named = parse_plan_config(
            "plan:\n  reading_theme: study\n",
            Path::new("/config.yml"),
        )
        .expect("named reading_theme");
        assert_eq!(named.reading_theme(), Some("STUDY"));
        let null_error = parse_plan_config(
            "plan:\n  reading_theme: null\n",
            Path::new("/config.yml"),
        )
        .expect_err("explicit null is a config error");
        assert!(matches!(null_error, ConfigError::Invalid(_)));
    }

    #[test]
    fn reading_type_is_canonical_and_theme_is_legacy_alias() {
        for key in ["reading_type", "reading_theme"] {
            let text = format!("plan:\n  {key}: study\n");
            let parsed = parse_plan_config(&text, Path::new("/config.yml"))
                .expect("reading type parses");
            assert_eq!(parsed.reading_theme(), Some("STUDY"));
        }
        let error = parse_plan_config(
            "plan:\n  reading_type: READ\n  reading_theme: READ\n",
            Path::new("/config.yml"),
        )
        .expect_err("both spellings conflict");
        assert!(error.message().contains("plan.reading_type"));
        assert!(error.message().contains("plan.reading_theme"));
    }

    #[test]
    fn default_type_parses_name_off_and_null() {
        for (text, expected) in [
            ("plan:\n  default_type: CHORE\n", Some("CHORE")),
            ("plan:\n  default_type: off\n", None),
            ("plan:\n  default_type: null\n", None),
            ("plan:\n", None),
        ] {
            let parsed = parse_plan_config(text, Path::new("/config.yml"))
                .expect("default type parses");
            assert_eq!(parsed.default_type(), expected);
        }
        for text in [
            "plan:\n  default_type: 'BUILD + FIX'\n",
            "plan:\n  default_type: 7\n",
            "plan:\n  default_type: []\n",
        ] {
            assert!(parse_plan_config(text, Path::new("/config.yml")).is_err());
        }
    }

    #[test]
    fn mistyped_plan_block_leaves_other_loaders_working() {
        for text in [
            "properties:\n  - name: priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - label: P1\n        value: high\n        min_days: 1\n        max_days: 1\nplan:\n  max_links: many\n",
            "properties:\n  - name: priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - label: P1\n        value: high\n        min_days: 1\n        max_days: 1\nplan:\n  link_unblocked: \"yes\"\n",
            "properties:\n  - name: priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - label: P1\n        value: high\n        min_days: 1\n        max_days: 1\nplan:\n  exempt: GTD\n",
            "properties:\n  - name: priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - label: P1\n        value: high\n        min_days: 1\n        max_days: 1\nplan:\n  reading_theme: BUILD + FIX\n",
            "properties:\n  - name: priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - label: P1\n        value: high\n        min_days: 1\n        max_days: 1\nplan:\n  reading_theme: null\n",
        ] {
            let path = Path::new("/config.yml");
            super::super::parse_priority_property(text, path)
                .expect("priority loader must ignore a mistyped plan block");
            super::super::parse_highlights_config(text, path)
                .expect("highlights loader must ignore a mistyped plan block");
            super::super::parse_gkeep_config(text, path)
                .expect("gkeep loader must ignore a mistyped plan block");
            let error = parse_plan_config(text, path)
                .expect_err("plan loader must still reject the mistyped block");
            assert!(matches!(error, ConfigError::Invalid(_)));
        }
    }
}
