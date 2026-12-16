//! `agents:` config block: where agent-run notes live and which host may
//! write for dispatch.
//!
//! `agents.folder` names the vault folder that holds
//! `<folder>/<YYYY>/<stem>.md` agent notes (default `agents`).
//! `agents.writer` names the one host whose dispatch-origin writes
//! (`bob agents anchor`, and later dispatch binds, updates, and refusals)
//! are allowed; unset refuses every dispatch write (fail closed). Manual
//! binds never read it. The block is unrelated to the `agent:` signature
//! block, which names the environment variables whose values sign record
//! notes.

use std::path::{Component, Path};

use serde::Deserialize;

use super::ConfigError;

/// Vault folder for agent notes when `agents.folder` is unset.
pub(crate) const DEFAULT_AGENTS_FOLDER: &str = "agents";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentsConfig {
    /// Vault-relative folder, validated: nonempty, relative, and made only
    /// of ordinary path segments.
    pub(crate) folder: String,
    /// `agents.writer`: the host allowed to make dispatch-origin writes.
    pub(crate) writer: WriterPin,
}

/// The `agents.writer` value. Only dispatch-origin writes read it, so a
/// malformed value refuses those writes without breaking `list`, `show`,
/// or manual binds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum WriterPin {
    /// Absent or null: every dispatch write refuses (fail closed).
    #[default]
    Unset,
    /// A trimmed, nonempty host label.
    Host(String),
    /// Not a nonempty string; the message names the key and the file.
    Invalid(String),
}

impl WriterPin {
    /// The configured host, when one is set and valid.
    pub(crate) fn host(&self) -> Option<&str> {
        match self {
            Self::Host(host) => Some(host),
            Self::Unset | Self::Invalid(_) => None,
        }
    }
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self {
            folder: DEFAULT_AGENTS_FOLDER.to_owned(),
            writer: WriterPin::Unset,
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawAgentsRoot {
    #[serde(default)]
    agents: Option<serde_yaml::Value>,
}

/// Load the `agents:` block. A missing file uses the defaults; a document
/// that does not parse or a malformed `agents:` block is a configuration
/// error naming the key. Only the `agents:` block is read, so unrelated
/// blocks never break agent-note commands.
pub(crate) fn load_agents_config(
    path: &Path,
) -> Result<AgentsConfig, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AgentsConfig::default());
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_agents_config(&text, path)
}

pub(crate) fn parse_agents_config(
    text: &str,
    path: &Path,
) -> Result<AgentsConfig, ConfigError> {
    let root: RawAgentsRoot = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;
    let Some(agents) = root.agents else {
        return Ok(AgentsConfig::default());
    };
    if agents.is_null() {
        return Ok(AgentsConfig::default());
    }
    let serde_yaml::Value::Mapping(mapping) = agents else {
        return Err(ConfigError::Invalid(format!(
            "agents in {} must be a mapping",
            path.display()
        )));
    };
    let writer = parse_writer(&mapping, path);
    let key = serde_yaml::Value::String("folder".to_owned());
    let folder = match mapping.get(&key) {
        None | Some(serde_yaml::Value::Null) => {
            return Ok(AgentsConfig {
                writer,
                ..AgentsConfig::default()
            });
        }
        Some(serde_yaml::Value::String(folder)) => folder.trim().to_owned(),
        Some(_) => {
            return Err(ConfigError::Invalid(format!(
                "agents.folder in {} must be a string",
                path.display()
            )));
        }
    };
    if folder.is_empty() {
        return Err(ConfigError::Invalid(format!(
            "agents.folder in {} must not be empty",
            path.display()
        )));
    }
    if !is_plain_relative_folder(&folder) {
        return Err(ConfigError::Invalid(format!(
            "agents.folder in {} must be a relative path without parent \
             segments",
            path.display()
        )));
    }
    Ok(AgentsConfig {
        folder: folder.trim_end_matches('/').to_owned(),
        writer,
    })
}

/// `agents.writer`: a nonempty host label, or unset (null or absent).
/// Any other value is [`WriterPin::Invalid`], never a load error.
fn parse_writer(mapping: &serde_yaml::Mapping, path: &Path) -> WriterPin {
    let key = serde_yaml::Value::String("writer".to_owned());
    match mapping.get(&key) {
        None | Some(serde_yaml::Value::Null) => WriterPin::Unset,
        Some(serde_yaml::Value::String(writer))
            if !writer.trim().is_empty() =>
        {
            WriterPin::Host(writer.trim().to_owned())
        }
        Some(_) => WriterPin::Invalid(format!(
            "agents.writer in {} must be a nonempty host label",
            path.display()
        )),
    }
}

/// A relative path made only of ordinary segments: no root, no `.`/`..`,
/// and no hidden (dot-prefixed) segment that note walkers would skip.
fn is_plain_relative_folder(folder: &str) -> bool {
    let path = Path::new(folder);
    let mut any = false;
    for component in path.components() {
        let Component::Normal(segment) = component else {
            return false;
        };
        if segment.to_str().is_none_or(|text| text.starts_with('.')) {
            return false;
        }
        any = true;
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<AgentsConfig, ConfigError> {
        parse_agents_config(text, Path::new("/config.yml"))
    }

    #[test]
    fn absent_and_null_blocks_use_the_default_folder() {
        for text in [
            "plan: {}\n",
            "agents: null\n",
            "agents: {}\n",
            "agents:\n  folder: null\n",
        ] {
            assert_eq!(parse(text).expect(text), AgentsConfig::default());
        }
        assert_eq!(AgentsConfig::default().folder, "agents");
    }

    #[test]
    fn folder_override_is_trimmed_and_kept_relative() {
        let config = parse("agents:\n  folder: ' runs/agents/ '\n")
            .expect("valid folder");
        assert_eq!(config.folder, "runs/agents");
    }

    #[test]
    fn writer_is_an_optional_trimmed_host_label() {
        assert_eq!(
            parse("agents: {}\n").expect("empty").writer,
            WriterPin::Unset
        );
        assert_eq!(
            parse("agents:\n  writer: null\n").expect("null").writer,
            WriterPin::Unset
        );
        let config = parse("agents:\n  writer: ' athena '\n").expect("writer");
        assert_eq!(config.writer.host(), Some("athena"));
        assert_eq!(config.folder, DEFAULT_AGENTS_FOLDER);
        let config = parse("agents:\n  folder: bots\n  writer: athena\n")
            .expect("both keys");
        assert_eq!(config.folder, "bots");
        assert_eq!(config.writer.host(), Some("athena"));
    }

    #[test]
    fn a_malformed_writer_never_breaks_the_folder() {
        for text in [
            "agents:\n  writer: ''\n",
            "agents:\n  writer: 3\n",
            "agents:\n  folder: bots\n  writer: [athena]\n",
        ] {
            let config = parse(text).expect(text);
            let WriterPin::Invalid(message) = &config.writer else {
                panic!("{text}: {:?}", config.writer);
            };
            assert!(message.contains("agents.writer"), "{text}: {message}");
            assert_eq!(config.writer.host(), None);
        }
    }

    #[test]
    fn unknown_sub_keys_are_ignored() {
        let config = parse("agents:\n  folder: bots\n  future: 1\n")
            .expect("valid block");
        assert_eq!(config.folder, "bots");
    }

    #[test]
    fn malformed_values_are_errors_naming_the_key() {
        for text in [
            "agents: [1]\n",
            "agents:\n  folder: 3\n",
            "agents:\n  folder: ''\n",
            "agents:\n  folder: /abs\n",
            "agents:\n  folder: ../out\n",
            "agents:\n  folder: a/../b\n",
            "agents:\n  folder: .hidden\n",
        ] {
            let error = parse(text).expect_err(text);
            assert!(error.message().contains("agents"), "{text}: {error}");
        }
    }

    #[test]
    fn the_signature_block_is_a_different_key() {
        let config = parse("agent:\n  name_env: [SASE_AGENT_NAME]\n")
            .expect("agent block is ignored here");
        assert_eq!(config, AgentsConfig::default());
    }
}
