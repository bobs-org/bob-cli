//! Generic agent signature: the first configured env var that names the agent.
//!
//! Bob ships with no configured names, so output is byte-identical to today
//! until Bryan's config lists `agent.name_env`. The value is the name —
//! `SASE_AGENT=1` cannot say _which_ agent ran. Resolution is generic on
//! purpose: record notes use it now and deploy provenance (`bob-cli-x1`)
//! reuses it later.

use super::config as bob_config;
use super::env as bob_env;

/// One resolved signer: the agent name plus the variable that provided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentSignature {
    pub(crate) name: String,
    pub(crate) source: String,
}

/// A resolution warning. The message names the **variable only**, never the
/// value, so secrets cannot leak into JSON or stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentWarning {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

pub(crate) const AGENT_CONFIG_INVALID: &str = "agent_config_invalid";
pub(crate) const AGENT_NAME_INVALID: &str = "agent_name_invalid";

/// Pure resolution: walk `name_env` in order. The first variable that is set
/// and non-blank after trim is the selected source; there is no fall-through
/// past it. A value that fails the NAME grammar warns and stays unattributed.
pub(crate) fn resolve_agent_signature(
    name_env: &[String],
    lookup: impl Fn(&str) -> Option<String>,
) -> (Option<AgentSignature>, Vec<AgentWarning>) {
    for variable in name_env {
        let Some(raw) = lookup(variable) else {
            continue;
        };
        if raw.trim().is_empty() {
            continue;
        }
        let name = raw.trim().to_owned();
        if is_valid_agent_name(&name) {
            return (
                Some(AgentSignature {
                    name,
                    source: variable.clone(),
                }),
                Vec::new(),
            );
        }
        return (
            None,
            vec![AgentWarning {
                code: AGENT_NAME_INVALID,
                message: format!(
                    "agent name from {variable} is invalid; writing unattributed",
                ),
            }],
        );
    }
    (None, Vec::new())
}

/// Resolve once per invocation, beside the clock read: load
/// `agent.name_env` from the host config and read env through
/// [`bob_env::var`] so [`bob_env::TestEnvGuard`] overrides win in tests.
/// A malformed block warns with `agent_config_invalid` and resolves human.
pub(crate) fn resolve_agent_for_records(
) -> (Option<AgentSignature>, Vec<AgentWarning>) {
    let (config, config_warnings) =
        bob_config::load_agent_config(&bob_config::config_path());
    let mut warnings: Vec<AgentWarning> = config_warnings
        .into_iter()
        .map(|message| AgentWarning {
            code: AGENT_CONFIG_INVALID,
            message,
        })
        .collect();
    let (signature, mut resolve_warnings) =
        resolve_agent_signature(&config.name_env, |key| bob_env::var(key).ok());
    warnings.append(&mut resolve_warnings);
    (signature, warnings)
}

/// Agent names: trim first, then require a full match of
/// `[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}` with at least one ASCII letter.
/// Accepts `research.91.grk` and `claude-code_2-1-341_agent`; rejects `1`
/// (a boolean var listed by mistake degrades safely), whitespace, `*`,
/// `·`, `—`, backticks, newlines, and control characters.
pub(crate) fn is_valid_agent_name(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.len() > 64 {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    let mut has_letter = first.is_ascii_alphabetic();
    for c in chars {
        if !(c.is_ascii_alphanumeric()
            || matches!(c, '.' | '_' | '@' | '+' | '-'))
        {
            return false;
        }
        has_letter = has_letter || c.is_ascii_alphabetic();
    }
    has_letter
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup<'a>(
        vars: &'a [(&'a str, &'a str)],
    ) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn first_set_wins_with_order_and_blank_skip() {
        let (signature, warnings) = resolve_agent_signature(
            &["A".to_owned(), "B".to_owned()],
            lookup(&[("B", "research.91.grk"), ("A", "  ")]),
        );
        assert_eq!(
            signature,
            Some(AgentSignature {
                name: "research.91.grk".to_owned(),
                source: "B".to_owned(),
            })
        );
        assert!(warnings.is_empty());
    }

    #[test]
    fn invalid_selected_source_warns_without_value_or_fallthrough() {
        let (signature, warnings) = resolve_agent_signature(
            &["A".to_owned(), "B".to_owned()],
            lookup(&[("A", "1"), ("B", "research.91.grk")]),
        );
        assert_eq!(signature, None);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, AGENT_NAME_INVALID);
        assert!(warnings[0].message.contains('A'));
        assert!(!warnings[0].message.contains('1'));
        // No fall-through past the invalid selected source.
        assert!(!warnings[0].message.contains('B'));
    }

    #[test]
    fn absent_or_empty_config_writes_human() {
        let (signature, warnings) =
            resolve_agent_signature(&[], lookup(&[("A", "x.y")]));
        assert_eq!(signature, None);
        assert!(warnings.is_empty());
        let (signature, warnings) =
            resolve_agent_signature(&["MISSING".to_owned()], lookup(&[]));
        assert_eq!(signature, None);
        assert!(warnings.is_empty());
    }

    #[test]
    fn name_grammar_vectors() {
        for valid in [
            "research.91.grk",
            "claude-code_2-1-341_agent",
            "a",
            "A1._@+-b",
        ] {
            assert!(is_valid_agent_name(valid), "{valid}");
        }
        for invalid in [
            "1",
            "",
            "   ",
            "has space",
            "has*star",
            "has·dot",
            "has—dash",
            "back`tick",
            "new\nline",
            "éclair",
            &"a".repeat(65),
            "-lead",
            ".lead",
        ] {
            assert!(!is_valid_agent_name(invalid), "{invalid:?}");
        }
    }
}
