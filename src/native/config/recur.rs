use std::path::Path;

use super::{ConfigError, RawConfig};

/// Which recurring occurrences receive an automatic chain relation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AutoLink {
    /// Link every non-checklist task, and checklist rows that leave a record
    /// or carry an authored block ID.
    #[default]
    Smart,
    /// Link every occurrence.
    All,
    /// Link only rows that are not GTD PRE/POST checklists.
    NonChecklist,
    /// Do not create recurrence-chain relations.
    Off,
}

impl AutoLink {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "smart" => Some(Self::Smart),
            "all" => Some(Self::All),
            "non_checklist" => Some(Self::NonChecklist),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// Recurring-task configuration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RecurConfig {
    pub(crate) auto_link: AutoLink,
}

#[allow(dead_code)] // Read by the task-completion surfaces in a later phase.
pub(crate) fn load_recur_config(
    path: &Path,
) -> Result<RecurConfig, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RecurConfig::default());
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_recur_config(&text, path)
}

pub(crate) fn parse_recur_config(
    text: &str,
    path: &Path,
) -> Result<RecurConfig, ConfigError> {
    let config: RawConfig = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;
    let Some(value) = config.recur else {
        return Ok(RecurConfig::default());
    };
    if value.is_null() {
        return Ok(RecurConfig::default());
    }
    let mapping = value.as_mapping().ok_or_else(|| {
        ConfigError::Invalid(format!(
            "recur in {} must be a mapping",
            path.display()
        ))
    })?;
    let key = serde_yaml::Value::String("auto_link".into());
    let auto_link = match mapping.get(&key) {
        None | Some(serde_yaml::Value::Null) => AutoLink::default(),
        Some(serde_yaml::Value::String(raw)) => AutoLink::parse(raw)
            .ok_or_else(|| {
                ConfigError::Invalid(format!(
                    "recur.auto_link in {} must be smart, all, non_checklist, or off (got {raw:?})",
                    path.display()
                ))
            })?,
        Some(other) => {
            return Err(ConfigError::Invalid(format!(
                "recur.auto_link in {} must be smart, all, non_checklist, or off (got {})",
                path.display(),
                serde_yaml::to_string(other).unwrap_or_default().trim()
            )));
        }
    };
    Ok(RecurConfig { auto_link })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<RecurConfig, ConfigError> {
        parse_recur_config(text, Path::new("config.yml"))
    }

    #[test]
    fn defaults_to_smart_and_accepts_each_scope() {
        assert_eq!(parse("").unwrap().auto_link, AutoLink::Smart);
        for (value, expected) in [
            ("smart", AutoLink::Smart),
            ("all", AutoLink::All),
            ("non_checklist", AutoLink::NonChecklist),
            ("off", AutoLink::Off),
        ] {
            assert_eq!(
                parse(&format!("recur:\n  auto_link: {value}\n"))
                    .unwrap()
                    .auto_link,
                expected
            );
        }
    }

    #[test]
    fn rejects_unknown_auto_link_scope() {
        let error = parse("recur:\n  auto_link: never\n").unwrap_err();
        assert!(error.to_string().contains("recur.auto_link"));
    }
}
