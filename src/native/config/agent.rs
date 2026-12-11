//! `agent:` config block: ordered env-var names whose value signs record notes.
//!
//! Bob ships the list empty, so without config every write is unattributed.
//! The listed variables' **values are written into the vault**.

use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AgentConfig {
    pub(crate) name_env: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawAgentRoot {
    #[serde(default)]
    agent: Option<serde_yaml::Value>,
}

/// Load the `agent:` block. A missing file or a document that does not parse
/// yields an empty config, because the whole-file loaders own that report.
/// A syntactically valid but malformed `agent:` block yields an empty list
/// plus one warning message; it never blocks a write.
pub(crate) fn load_agent_config(path: &Path) -> (AgentConfig, Vec<String>) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (AgentConfig::default(), Vec::new());
        }
        Err(error) => {
            return (
                AgentConfig::default(),
                vec![format!(
                    "agent config in {} could not be read ({error}); writing unattributed",
                    path.display(),
                )],
            );
        }
    };
    parse_agent_config(&text, path)
}

fn parse_agent_config(
    path_text: &str,
    path: &Path,
) -> (AgentConfig, Vec<String>) {
    let Ok(root) = serde_yaml::from_str::<RawAgentRoot>(path_text) else {
        return (AgentConfig::default(), Vec::new());
    };
    let Some(agent) = root.agent else {
        return (AgentConfig::default(), Vec::new());
    };
    if agent.is_null() {
        return (AgentConfig::default(), Vec::new());
    }
    let serde_yaml::Value::Mapping(mapping) = agent else {
        return (AgentConfig::default(), vec![malformed_message(path)]);
    };
    let key = serde_yaml::Value::String("name_env".to_owned());
    let Some(raw_list) = mapping.get(&key) else {
        return (AgentConfig::default(), Vec::new());
    };
    if raw_list.is_null() {
        return (AgentConfig::default(), Vec::new());
    }
    let serde_yaml::Value::Sequence(items) = raw_list else {
        return (AgentConfig::default(), vec![malformed_message(path)]);
    };
    let mut names = Vec::new();
    for item in items {
        let serde_yaml::Value::String(name) = item else {
            return (AgentConfig::default(), vec![malformed_message(path)]);
        };
        if !is_valid_env_name(name) {
            return (AgentConfig::default(), vec![malformed_message(path)]);
        }
        names.push(name.clone());
    }
    (AgentConfig { name_env: names }, Vec::new())
}

fn malformed_message(path: &Path) -> String {
    format!(
        "agent config in {} is invalid (expected `agent: {{ name_env: [...] }}` with identifier entries); writing unattributed",
        path.display(),
    )
}

/// Env-var names: `[A-Za-z_][A-Za-z0-9_]*`.
pub(crate) fn is_valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> (AgentConfig, Vec<String>) {
        parse_agent_config(text, Path::new("/config.yml"))
    }

    #[test]
    fn absent_and_empty_blocks_mean_unset() {
        assert_eq!(parse("plan: {}\n").0, AgentConfig::default());
        assert_eq!(parse("agent: null\n").0, AgentConfig::default());
        assert_eq!(parse("agent: {}\n").0, AgentConfig::default());
        assert_eq!(
            parse("agent:\n  name_env: null\n").0,
            AgentConfig::default()
        );
        assert_eq!(
            parse("agent:\n  name_env: []\n").0.name_env,
            Vec::<String>::new()
        );
        assert!(parse("agent: {}\n").1.is_empty());
    }

    #[test]
    fn unknown_sub_keys_are_ignored() {
        let (config, warnings) =
            parse("agent:\n  name_env: [A_B]\n  future: 1\n");
        assert_eq!(config.name_env, vec!["A_B".to_owned()]);
        assert!(warnings.is_empty());
    }

    #[test]
    fn malformed_blocks_warn_and_resolve_empty() {
        for text in [
            "agent: [1]\n",
            "agent:\n  name_env: SASE_AGENT_NAME\n",
            "agent:\n  name_env: [1]\n",
            "agent:\n  name_env: ['']\n",
            "agent:\n  name_env: ['9LIVES']\n",
            "agent:\n  name_env: ['HAS-DASH']\n",
        ] {
            let (config, warnings) = parse(text);
            assert_eq!(config, AgentConfig::default(), "{text}");
            assert_eq!(warnings.len(), 1, "{text}");
            assert!(warnings[0].contains("agent config"), "{text}");
        }
    }

    #[test]
    fn unparsable_documents_stay_silent() {
        let (config, warnings) = parse("agent: [unclosed\n");
        assert_eq!(config, AgentConfig::default());
        assert!(warnings.is_empty());
    }
}
