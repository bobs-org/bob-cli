//! `notes:` config block: which hosts are servers for the shared notes.
//!
//! `notes.servers` lists host labels as [`hostname_slug`] prints them. Vault
//! sync reads it to decide whose version of a competing change stays in a
//! note: the Mac's own version there, and the version from `origin/master`
//! on a listed server, so every host settles one conflict the same way.
//!
//! [`hostname_slug`]: crate::native::vault_sync::hostname_slug

use std::path::Path;

use serde::Deserialize;

use super::ConfigError;
use crate::native::writer_pin::host_slug;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NotesConfig {
    /// Host slugs. Empty when the key is unset: no host has a role yet.
    pub(crate) servers: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawNotesRoot {
    #[serde(default)]
    notes: Option<serde_yaml::Value>,
}

/// Load the `notes:` block. A missing file, block, or key is the default.
pub(crate) fn load_notes_config(
    path: &Path,
) -> Result<NotesConfig, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_notes_config(&text, path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(NotesConfig::default())
        }
        Err(error) => Err(ConfigError::Read(format!(
            "read {}: {error}",
            path.display()
        ))),
    }
}

fn parse_notes_config(
    text: &str,
    path: &Path,
) -> Result<NotesConfig, ConfigError> {
    let invalid = |message: &str| {
        ConfigError::Invalid(format!("{message} in {}", path.display()))
    };
    let root: RawNotesRoot = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;
    let mapping = match root.notes {
        None | Some(serde_yaml::Value::Null) => {
            return Ok(NotesConfig::default());
        }
        Some(serde_yaml::Value::Mapping(mapping)) => mapping,
        Some(_) => return Err(invalid("notes must be a mapping")),
    };
    let entries = match mapping.get("servers") {
        None | Some(serde_yaml::Value::Null) => {
            return Ok(NotesConfig::default());
        }
        Some(serde_yaml::Value::Sequence(entries)) => entries,
        Some(_) => {
            return Err(invalid("notes.servers must be a list of host names"));
        }
    };
    let mut servers = Vec::new();
    for entry in entries {
        let slug = entry.as_str().map(host_slug).unwrap_or_default();
        if slug.is_empty() {
            return Err(invalid(
                "notes.servers must hold only nonempty host names",
            ));
        }
        if !servers.contains(&slug) {
            servers.push(slug);
        }
    }
    Ok(NotesConfig { servers })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn servers(text: &str) -> Result<Vec<String>, String> {
        parse_notes_config(text, Path::new("/c.yml"))
            .map(|config| config.servers)
            .map_err(|error| error.to_string())
    }

    #[test]
    fn unset_servers_give_no_host_a_role() {
        for text in ["", "agent: {}\n", "notes:\n", "notes:\n  servers:\n"] {
            assert_eq!(servers(text), Ok(Vec::new()), "{text:?}");
        }
    }

    #[test]
    fn servers_are_compared_as_slugs() {
        assert_eq!(
            servers("notes:\n  servers: [Athena, apollo.local, athena]\n"),
            Ok(vec!["athena".to_string(), "apollo-local".to_string()])
        );
    }

    #[test]
    fn malformed_servers_name_the_key_and_the_file() {
        for text in [
            "notes: [athena]\n",
            "notes:\n  servers: athena\n",
            "notes:\n  servers: [1]\n",
            "notes:\n  servers: ['--']\n",
        ] {
            let error = servers(text).expect_err(text);
            assert!(error.contains("notes"), "{error}");
            assert!(error.contains("/c.yml"), "{error}");
        }
    }
}
