//! One fail-closed host-pin check for `<area>.writer` config keys.
//!
//! A writer pin names the one host allowed to make a class of vault writes.
//! [`check_writer`] is the shared comparison: an unset pin, or a pin that
//! names another host, refuses. The refusal names the config key and the
//! configured host, so the fix is one line of config. Hosts compare as the
//! slug [`super::vault_sync::hostname_slug`] prints (`HOSTNAME`, else
//! `hostname`, lower-cased with other characters folded to `-`), so
//! `Athena` and `athena` name the same writer.
//!
//! `agents.writer` gates the dispatch-origin `bob agents` writes. The older
//! Gmail pin (`gmail.writer`) is fail-open when unset and keeps its own
//! checks.

use super::vault_sync::hostname_slug;

/// Why a pinned write may not run on this host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WriterRefusal {
    /// The config key, such as `agents.writer`.
    pub(crate) pin: String,
    /// The configured writer as written, or `None` when the key is unset.
    pub(crate) configured: Option<String>,
    /// This host's slug.
    pub(crate) host: String,
}

impl WriterRefusal {
    /// One sentence naming the key, the configured host, and the fix.
    pub(crate) fn message(&self) -> String {
        let Self {
            pin,
            configured,
            host,
        } = self;
        match configured {
            None => format!(
                "{pin} is unset, so this host ({host}) refuses the write; \
                 set {pin}: {host} in the Bob config of the one writer host"
            ),
            Some(writer) => format!(
                "this host ({host}) is not the writer: {pin} is {writer}; \
                 run the write on {writer}, or set {pin}: {host}"
            ),
        }
    }
}

/// Refuse unless `configured_host` names this host. Fail closed: an unset
/// (or blank) pin refuses too.
pub(crate) fn check_writer(
    pin_name: &str,
    configured_host: Option<&str>,
) -> Result<(), WriterRefusal> {
    check_writer_on(pin_name, configured_host, &hostname_slug())
}

/// [`check_writer`] against an explicit host slug.
pub(crate) fn check_writer_on(
    pin_name: &str,
    configured_host: Option<&str>,
    host: &str,
) -> Result<(), WriterRefusal> {
    let configured = configured_host
        .map(str::trim)
        .filter(|writer| !writer.is_empty());
    match configured {
        Some(writer) if host_slug(writer) == host => Ok(()),
        _ => Err(WriterRefusal {
            pin: pin_name.to_owned(),
            configured: configured.map(str::to_owned),
            host: host.to_owned(),
        }),
    }
}

/// A host label as a slug: ASCII letters and digits lower-cased, `-` and
/// `_` kept, every other character `-`, and edge dashes trimmed.
pub(crate) fn host_slug(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_matching_pin_passes_and_compares_as_a_slug() {
        assert_eq!(
            check_writer_on("agents.writer", Some("athena"), "athena"),
            Ok(())
        );
        assert_eq!(
            check_writer_on("agents.writer", Some(" Athena "), "athena"),
            Ok(())
        );
        assert_eq!(
            check_writer_on(
                "agents.writer",
                Some("athena.local"),
                "athena-local"
            ),
            Ok(())
        );
    }

    #[test]
    fn an_unset_or_blank_pin_fails_closed() {
        for configured in [None, Some(""), Some("   ")] {
            let refusal =
                check_writer_on("agents.writer", configured, "apollo")
                    .expect_err("unset refuses");
            assert_eq!(refusal.configured, None);
            assert_eq!(refusal.host, "apollo");
            let message = refusal.message();
            assert!(message.contains("agents.writer is unset"), "{message}");
            assert!(message.contains("set agents.writer: apollo"), "{message}");
        }
    }

    #[test]
    fn another_host_refuses_naming_the_key_and_the_writer() {
        let refusal =
            check_writer_on("agents.writer", Some("athena"), "apollo")
                .expect_err("other host refuses");
        assert_eq!(refusal.pin, "agents.writer");
        assert_eq!(refusal.configured.as_deref(), Some("athena"));
        let message = refusal.message();
        assert!(message.contains("this host (apollo)"), "{message}");
        assert!(message.contains("agents.writer is athena"), "{message}");
        assert!(message.contains("run the write on athena"), "{message}");
    }

    #[test]
    fn host_slug_matches_the_hostname_slug_rules() {
        assert_eq!(host_slug("Athena.Local"), "athena-local");
        assert_eq!(host_slug("-mac_mini-"), "mac_mini");
        assert_eq!(host_slug("..."), "");
    }
}
