use std::path::Path;

#[cfg(test)]
use serde::Deserialize;

use super::{load_startup_config, ConfigError};

/// Default vault-root note stem when `vault.root_file` is unset.
pub(crate) const DEFAULT_ROOT_FILE: &str = "root";

/// Reserved stems that have fixed vault or capture jobs and cannot name
/// the vault root.
pub(crate) const RESERVED_ROOT_FILES: &[&str] = &[
    "area",
    "project",
    "type",
    "bank",
    "dash",
    "all_time",
    "inbox",
    "mac_inbox",
    "gmail_inbox",
    "gkeep_inbox",
    "meet_inbox",
];

#[cfg(test)]
#[derive(Debug, Deserialize)]
struct RawVaultConfig {
    #[serde(default)]
    vault: Option<serde_yaml::Value>,
}

pub(crate) fn load_vault_root_file(
    path: &Path,
) -> Result<Option<String>, ConfigError> {
    load_startup_config(path).vault_root_file
}

#[cfg(test)]
pub(crate) fn parse_vault_root_file(
    text: &str,
    path: &Path,
) -> Result<Option<String>, ConfigError> {
    let Ok(config) = serde_yaml::from_str::<RawVaultConfig>(text) else {
        return Ok(None);
    };
    parse_vault_root_file_value(config.vault, path)
}

pub(crate) fn parse_vault_root_file_value(
    vault: Option<serde_yaml::Value>,
    path: &Path,
) -> Result<Option<String>, ConfigError> {
    let Some(vault) = vault else {
        return Ok(None);
    };
    if vault.is_null() {
        return Ok(None);
    }
    let serde_yaml::Value::Mapping(mapping) = vault else {
        return Err(ConfigError::Invalid(format!(
            "vault in {} must be a mapping; got {}",
            path.display(),
            format_yaml_value(&vault)
        )));
    };
    let Some(value) =
        mapping.get(serde_yaml::Value::String("root_file".to_owned()))
    else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(raw) = value.as_str() else {
        return Err(ConfigError::Invalid(format!(
            "vault.root_file in {} must be a note stem string without .md; got {}",
            path.display(),
            format_yaml_value(value)
        )));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ConfigError::Invalid(format!(
            "vault.root_file in {} must be a nonempty note stem without .md; got {raw:?}",
            path.display()
        )));
    }
    if RESERVED_ROOT_FILES.contains(&trimmed) {
        return Err(ConfigError::Invalid(format!(
            "vault.root_file in {} cannot use reserved name {trimmed:?}",
            path.display()
        )));
    }
    if !is_valid_root_file(trimmed) {
        return Err(ConfigError::Invalid(format!(
            "vault.root_file in {} must match ^[a-z0-9_][a-z0-9_-]*$ with a lowercase letter (without .md); got {raw:?}",
            path.display()
        )));
    }
    Ok(Some(trimmed.to_owned()))
}

pub(crate) fn is_valid_root_file(stem: &str) -> bool {
    let bytes = stem.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !matches!(first, b'a'..=b'z' | b'0'..=b'9' | b'_') {
        return false;
    }
    if !bytes
        .iter()
        .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    {
        return false;
    }
    if !bytes.iter().any(u8::is_ascii_lowercase) {
        return false;
    }
    !RESERVED_ROOT_FILES.contains(&stem)
}

fn format_yaml_value(value: &serde_yaml::Value) -> String {
    match value {
        serde_yaml::Value::Null => "null".to_owned(),
        serde_yaml::Value::Bool(flag) => flag.to_string(),
        serde_yaml::Value::Number(number) => number.to_string(),
        serde_yaml::Value::String(text) => format!("{text:?}"),
        other => serde_yaml::to_string(other)
            .map(|rendered| rendered.trim().replace('\n', " "))
            .unwrap_or_else(|_| format!("{other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Option<String>, ConfigError> {
        parse_vault_root_file(text, Path::new("/config.yml"))
    }

    #[test]
    fn vault_root_file_is_optional_and_null_or_unparseable_means_unset() {
        assert_eq!(parse("plan: {}\n").unwrap(), None);
        assert_eq!(parse("vault: null\n").unwrap(), None);
        assert_eq!(parse("vault: {}\n").unwrap(), None);
        assert_eq!(parse("vault:\n  root_file: null\n").unwrap(), None);
        assert_eq!(parse("::: not valid yaml [[[\n").unwrap(), None);
    }

    #[test]
    fn accepts_valid_vault_root_file_examples_and_trims() {
        for (raw, expected) in [
            ("root", "root"),
            ("life", "life"),
            ("my_life", "my_life"),
            ("top-1", "top-1"),
            ("  life  ", "life"),
            ("_life", "_life"),
            ("0life", "0life"),
        ] {
            let yaml = format!("vault:\n  root_file: \"{raw}\"\n");
            assert_eq!(
                parse(&yaml).unwrap(),
                Some(expected.to_owned()),
                "raw={raw:?}"
            );
        }
    }

    #[test]
    fn rejects_invalid_vault_root_file_examples_with_key_value_and_path() {
        for (yaml, needle) in [
            ("vault:\n  root_file: ''\n", "\"\""),
            ("vault:\n  root_file: '   '\n", "\"   \""),
            ("vault:\n  root_file: Life\n", "Life"),
            ("vault:\n  root_file: life.md\n", "life.md"),
            ("vault:\n  root_file: a/b\n", "a/b"),
            ("vault:\n  root_file: '2026'\n", "2026"),
            ("vault:\n  root_file: -life\n", "-life"),
            ("vault:\n  root_file: 42\n", "42"),
            ("vault:\n  root_file: true\n", "true"),
            ("vault:\n  root_file: [life]\n", "life"),
        ] {
            let error = parse(yaml).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("vault.root_file")
                    && message.contains("/config.yml")
                    && message.contains(needle),
                "yaml={yaml:?} message={message:?}"
            );
        }
    }

    #[test]
    fn rejects_all_reserved_root_file_names() {
        for reserved in RESERVED_ROOT_FILES {
            let yaml = format!("vault:\n  root_file: {reserved}\n");
            let error = parse(&yaml).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("vault.root_file")
                    && message.contains("/config.yml")
                    && message.contains(reserved),
                "reserved={reserved:?} message={message:?}"
            );
        }
    }

    #[test]
    fn rejects_malformed_vault_block_with_key_value_and_path() {
        for (yaml, needle) in [
            ("vault: 42\n", "42"),
            ("vault: life\n", "life"),
            ("vault: [life]\n", "life"),
        ] {
            let error = parse(yaml).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("vault")
                    && message.contains("/config.yml")
                    && message.contains(needle),
                "yaml={yaml:?} message={message:?}"
            );
        }
    }

    #[test]
    fn load_reports_missing_as_unset_and_read_error_as_read() {
        let temp = tempfile::tempdir().expect("tempdir");
        let missing = temp.path().join("missing.yml");
        assert_eq!(load_vault_root_file(&missing).unwrap(), None);

        // Reading a directory triggers a non-NotFound read error.
        let error = load_vault_root_file(temp.path()).unwrap_err();
        assert!(
            matches!(error, ConfigError::Read(_)),
            "expected Read error, got {error:?}"
        );
    }

    #[test]
    fn shared_startup_parse_evaluates_timezone_and_vault_independently() {
        let temp = tempfile::tempdir().expect("tempdir");
        let bad_vault = temp.path().join("bad-vault.yml");
        std::fs::write(
            &bad_vault,
            "timezone: America/New_York\nvault:\n  root_file: Life\n",
        )
        .unwrap();
        assert_eq!(
            super::super::load_day_timezone(&bad_vault).unwrap(),
            Some(chrono_tz::America::New_York)
        );
        assert!(load_vault_root_file(&bad_vault).is_err());

        let bad_tz = temp.path().join("bad-tz.yml");
        std::fs::write(
            &bad_tz,
            "timezone: Mars/Olympus\nvault:\n  root_file: life\n",
        )
        .unwrap();
        assert!(super::super::load_day_timezone(&bad_tz).is_err());
        assert_eq!(
            load_vault_root_file(&bad_tz).unwrap(),
            Some("life".to_owned())
        );
    }
}
