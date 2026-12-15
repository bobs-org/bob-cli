//! Generic agent signature: the first configured env var that names the agent.
//!
//! Bob ships with no configured names, so output is byte-identical to today
//! until Bryan's config lists `agent.name_env`. The value is the name —
//! `SASE_AGENT=1` cannot say _which_ agent ran — qualified with this host's
//! label (`apollo.research.91.grk`), because per-run agent names are only
//! unique on one machine. Resolution is generic on purpose: record notes use
//! it now and deploy provenance (`bob-cli-x1`) reuses it later.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use super::config as bob_config;
use super::env as bob_env;

/// One resolved signer: the host-qualified agent name
/// (`apollo.research.91.grk`) plus the variable that provided it.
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
/// past it. A valid value is signed as `HOST.value`, where `host` yields this
/// machine's label and is called only once a value passes. A value that
/// fails the NAME grammar, alone or once qualified, warns and stays
/// unattributed.
pub(crate) fn resolve_agent_signature(
    name_env: &[String],
    lookup: impl Fn(&str) -> Option<String>,
    host: impl FnOnce() -> String,
) -> (Option<AgentSignature>, Vec<AgentWarning>) {
    for variable in name_env {
        let Some(raw) = lookup(variable) else {
            continue;
        };
        if raw.trim().is_empty() {
            continue;
        }
        let value = raw.trim();
        if is_valid_agent_name(value) {
            let name = format!("{}.{value}", host());
            if is_valid_agent_name(&name) {
                return (
                    Some(AgentSignature {
                        name,
                        source: variable.clone(),
                    }),
                    Vec::new(),
                );
            }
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

/// One resolution: the signer, when one resolved, plus its warnings.
pub(crate) type AgentResolution = (Option<AgentSignature>, Vec<AgentWarning>);

/// Whether an agent runs this command: a signer resolved, or the selected
/// `agent.name_env` variable holds a value the NAME grammar rejects. Writers
/// that refuse agent actions use this, so a malformed name cannot slip an
/// agent through as a human.
pub(crate) fn agent_present(
    signature: Option<&AgentSignature>,
    warnings: &[AgentWarning],
) -> bool {
    signature.is_some()
        || warnings
            .iter()
            .any(|warning| warning.code == AGENT_NAME_INVALID)
}

thread_local! {
    /// Per-thread request-scoped resolution. One `bob capture`,
    /// `capture-parse`, or `capture-complete` invocation (including every
    /// pull-in replan inside it) shares one config read and one signer:
    /// one gesture, one name. Served and stored only while a
    /// `RequestScope` is active and keyed by the config path, so outside a
    /// scope every call re-reads and thread-local env overrides still win.
    static REQUEST_AGENT_CACHE: RefCell<Option<(PathBuf, AgentResolution)>> =
        const { RefCell::new(None) };
}

#[cfg(test)]
static AGENT_CONFIG_LOADS: std::sync::Mutex<Vec<(PathBuf, usize)>> =
    std::sync::Mutex::new(Vec::new());

/// How many times this process loaded the `agent` block from `config`.
/// Keyed by path so parallel tests on their own configs stay independent.
#[cfg(test)]
pub(crate) fn test_agent_config_load_count(config: &Path) -> usize {
    AGENT_CONFIG_LOADS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .find_map(|(path, count)| (path == config).then_some(*count))
        .unwrap_or(0)
}

#[cfg(test)]
fn bump_agent_config_load_count(config: &Path) {
    let mut counts = AGENT_CONFIG_LOADS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some((_, count)) = counts.iter_mut().find(|(path, _)| path == config)
    {
        *count += 1;
    } else {
        counts.push((config.to_path_buf(), 1));
    }
}

/// Clear the per-thread request resolution. Called by capture's
/// `RequestScope` on outermost entry and drop so a later request never
/// reuses this one's signer.
pub(crate) fn clear_request_agent_cache() {
    REQUEST_AGENT_CACHE.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

/// Capture's resolution: at most one config read per request scope, so a
/// batch that touches two records — or a pull-in probe and its final
/// replan — signs with one name. Outside a scope this is
/// [`resolve_agent_for_records`].
pub(crate) fn resolve_agent_for_request() -> AgentResolution {
    let config = bob_config::config_path();
    let active = crate::native::request_scope::is_active();
    if active
        && let Some(cached) = REQUEST_AGENT_CACHE.with(|slot| {
            slot.borrow()
                .as_ref()
                .filter(|(path, _)| *path == config)
                .map(|(_, resolution)| resolution.clone())
        })
    {
        return cached;
    }
    let resolution = resolve_agent_from(&config);
    if active {
        REQUEST_AGENT_CACHE.with(|slot| {
            *slot.borrow_mut() = Some((config, resolution.clone()));
        });
    }
    resolution
}

/// Resolve once per invocation, beside the clock read: load
/// `agent.name_env` from the host config and read env through
/// [`bob_env::var`] so [`bob_env::TestEnvGuard`] overrides win in tests.
/// A malformed block warns with `agent_config_invalid` and resolves human.
pub(crate) fn resolve_agent_for_records() -> AgentResolution {
    resolve_agent_from(&bob_config::config_path())
}

fn resolve_agent_from(config: &Path) -> AgentResolution {
    #[cfg(test)]
    bump_agent_config_load_count(config);
    let (config, config_warnings) = bob_config::load_agent_config(config);
    let mut warnings: Vec<AgentWarning> = config_warnings
        .into_iter()
        .map(|message| AgentWarning {
            code: AGENT_CONFIG_INVALID,
            message,
        })
        .collect();
    let (signature, mut resolve_warnings) = resolve_agent_signature(
        &config.name_env,
        |key| bob_env::var(key).ok(),
        super::vault_sync::hostname_slug,
    );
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

    fn host() -> String {
        "apollo".to_owned()
    }

    #[test]
    fn first_set_wins_with_order_and_blank_skip() {
        let (signature, warnings) = resolve_agent_signature(
            &["A".to_owned(), "B".to_owned()],
            lookup(&[("B", " research.91.grk "), ("A", "  ")]),
            host,
        );
        assert_eq!(
            signature,
            Some(AgentSignature {
                name: "apollo.research.91.grk".to_owned(),
                source: "B".to_owned(),
            })
        );
        assert!(warnings.is_empty());
    }

    #[test]
    fn host_label_is_read_only_for_a_valid_value() {
        let (signature, warnings) = resolve_agent_signature(
            &["A".to_owned()],
            lookup(&[("A", "1")]),
            || panic!("an invalid value never reads the host label"),
        );
        assert_eq!(signature, None);
        assert_eq!(warnings[0].code, AGENT_NAME_INVALID);
        let (signature, _) =
            resolve_agent_signature(&["A".to_owned()], lookup(&[]), || {
                panic!("no selected source never reads the host label")
            });
        assert_eq!(signature, None);
    }

    #[test]
    fn qualified_name_must_still_pass_the_grammar() {
        // 60 characters alone, 67 once `apollo.` qualifies it.
        let value = "a".repeat(60);
        let (signature, warnings) = resolve_agent_signature(
            &["A".to_owned()],
            lookup(&[("A", value.as_str())]),
            host,
        );
        assert_eq!(signature, None);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, AGENT_NAME_INVALID);
        assert!(!warnings[0].message.contains(&value));
        // A host label the grammar rejects degrades the same way.
        let (signature, warnings) = resolve_agent_signature(
            &["A".to_owned()],
            lookup(&[("A", "research.91.grk")]),
            || "_odd".to_owned(),
        );
        assert_eq!(signature, None);
        assert_eq!(warnings[0].code, AGENT_NAME_INVALID);
    }

    #[test]
    fn invalid_selected_source_warns_without_value_or_fallthrough() {
        let (signature, warnings) = resolve_agent_signature(
            &["A".to_owned(), "B".to_owned()],
            lookup(&[("A", "1"), ("B", "research.91.grk")]),
            host,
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
            resolve_agent_signature(&[], lookup(&[("A", "x.y")]), host);
        assert_eq!(signature, None);
        assert!(warnings.is_empty());
        let (signature, warnings) =
            resolve_agent_signature(&["MISSING".to_owned()], lookup(&[]), host);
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
