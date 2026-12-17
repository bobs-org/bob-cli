//! Validated producer attribution shared by reference import and readers.
//!
//! Producer URLs are stored as attribution only. This module validates and
//! preserves their spelling; it never fetches or executes them.

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentProducer {
    pub(crate) name: String,
    pub(crate) url: Option<String>,
}

impl AgentProducer {
    /// Validate explicit producer input. Surrounding whitespace is trimmed
    /// from both fields; URL path/query/fragment spelling is otherwise kept.
    // The following creation phase wires this seam to `bob ref create` input.
    #[allow(dead_code)]
    pub(crate) fn validate(
        name: &str,
        url: Option<&str>,
    ) -> Result<Self, &'static str> {
        let name = validate_name(name)?;
        let url = url.map(validate_url).transpose()?;
        Ok(Self { name, url })
    }

    /// Read stored producer metadata without making old notes unreadable.
    /// Invalid names suppress attribution; an invalid URL is dropped while
    /// retaining an otherwise safe name-only byline.
    pub(crate) fn from_stored(
        name: Option<&str>,
        url: Option<&str>,
    ) -> Option<Self> {
        let name = validate_name(name?).ok()?;
        let url = url.and_then(|url| validate_url(url).ok());
        Some(Self { name, url })
    }
}

fn validate_name(raw: &str) -> Result<String, &'static str> {
    let name = raw.trim_matches(' ');
    let bytes = name.as_bytes();
    if !(1..=64).contains(&bytes.len())
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes.iter().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(*byte, b'.' | b'_' | b'@' | b'+' | b'-')
        })
        || !bytes.iter().any(u8::is_ascii_alphabetic)
    {
        return Err("agent name must be 1–64 safe ASCII characters and contain a letter");
    }
    Ok(name.to_string())
}

fn validate_url(raw: &str) -> Result<String, &'static str> {
    let value = raw.trim_matches(' ');
    if value.is_empty()
        || value.contains('\\')
        || raw_authority_has_userinfo(value)
        || value.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || is_bidi_control(character)
        })
        || !valid_percent_escapes(value)
    {
        return Err(
            "agent URL contains unsafe characters or an invalid escape",
        );
    }

    let parsed = Url::parse(value)
        .map_err(|_| "agent URL must be an absolute HTTP(S) URL with a host")?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none_or(str::is_empty)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("agent URL must be an absolute HTTP(S) URL with a host and no userinfo");
    }
    Ok(value.to_string())
}

fn raw_authority_has_userinfo(value: &str) -> bool {
    value
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
        .is_none_or(|authority| authority.contains('@'))
}

fn valid_percent_escapes(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len()
                || !bytes[index + 1].is_ascii_hexdigit()
                || !bytes[index + 2].is_ascii_hexdigit()
            {
                return false;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    true
}

fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}

#[cfg(test)]
mod tests {
    use super::AgentProducer;

    #[test]
    fn validates_names_and_trims_surrounding_spaces() {
        assert_eq!(
            AgentProducer::validate("  research.9n.final  ", None)
                .expect("valid producer")
                .name,
            "research.9n.final"
        );
        assert!(AgentProducer::validate("true", None).is_ok());
        for name in ["", "123", "-lead", "bad/name", "<lead>", "a\nb"] {
            assert!(AgentProducer::validate(name, None).is_err(), "{name:?}");
        }
        assert!(AgentProducer::validate(&"a".repeat(65), None).is_err());
    }

    #[test]
    fn validates_urls_without_rewriting_their_spelling() {
        let producer = AgentProducer::validate(
            "lead",
            Some(" https://Example.com/Case%2fPath?q=X#Part "),
        )
        .expect("valid URL");
        assert_eq!(
            producer.url.as_deref(),
            Some("https://Example.com/Case%2fPath?q=X#Part")
        );
        for url in [
            "javascript:alert(1)",
            "https://user@example.com/",
            "https://@example.com/",
            "https://example.com/bad%2",
            "https://example.com/a\\b",
            "https://example.com/a b",
            "\nhttps://example.com/lead",
            "https://example.com/\u{202e}txt",
        ] {
            assert!(
                AgentProducer::validate("lead", Some(url)).is_err(),
                "{url:?}"
            );
        }
    }

    #[test]
    fn stored_bad_urls_fall_back_to_safe_name_only() {
        assert_eq!(
            AgentProducer::from_stored(
                Some("lead"),
                Some("https://example.com/%zz")
            ),
            Some(AgentProducer {
                name: "lead".into(),
                url: None,
            })
        );
        assert!(AgentProducer::from_stored(Some("<bad>"), None).is_none());
    }
}
