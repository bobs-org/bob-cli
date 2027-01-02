//! Shared parser for a task-owned SASE fence opener's info string.
//!
//! The first word is `sase` in any case. Nothing else, or exactly one
//! `@machine` token, may follow. Any other trailing text is an invalid SASE
//! opener, never an ordinary fence. Writers emit the lowercase canonical
//! form `sase` or `sase @name`.

/// Diagnostic code when the info string starts with `sase` but is not a
/// bare opener or a single `@machine` token.
pub(crate) const INVALID_SASE_OPENER: &str = "invalid_sase_opener";

/// The reserved machine word of a task whose machine Bob picks once its agent
/// can start. No `agents.machines` row can have this name.
pub(crate) const AUTO_MACHINE: &str = "auto";

/// How a fence info string relates to the SASE recipe language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SaseOpener {
    /// First word is not `sase`; this is an ordinary fence.
    NotSase,
    /// `sase` alone, or `sase @machine` with a canonical lowercase slug.
    Valid { machine: Option<String> },
    /// First word is `sase`, but the rest is not exactly one `@machine`.
    Invalid,
}

impl SaseOpener {
    /// True when this info string is a SASE candidate, including invalid
    /// trailing text. Ordinary fences return false.
    pub(crate) fn is_sase(&self) -> bool {
        !matches!(self, Self::NotSase)
    }

    /// Canonical machine slug when the opener is valid and names one.
    pub(crate) fn machine(&self) -> Option<&str> {
        match self {
            Self::Valid {
                machine: Some(name),
            } => Some(name.as_str()),
            _ => None,
        }
    }
}

/// Parse a fence info string, including leading and trailing whitespace.
pub(crate) fn parse_sase_opener(info: &str) -> SaseOpener {
    let mut words = info.split_whitespace();
    let Some(first) = words.next() else {
        return SaseOpener::NotSase;
    };
    if !first.eq_ignore_ascii_case("sase") {
        return SaseOpener::NotSase;
    }
    match words.next() {
        None => SaseOpener::Valid { machine: None },
        Some(token) if words.next().is_none() => {
            match parse_machine_token(token) {
                Some(machine) => SaseOpener::Valid {
                    machine: Some(machine),
                },
                None => SaseOpener::Invalid,
            }
        }
        Some(_) => SaseOpener::Invalid,
    }
}

/// True when `info` opens a SASE fence, including invalid trailing text.
pub(crate) fn is_sase_info(info: &str) -> bool {
    parse_sase_opener(info).is_sase()
}

/// Canonical lowercase slug from `@Name` or `Name`, when the rest is a
/// machine slug.
pub(crate) fn parse_machine_token(token: &str) -> Option<String> {
    let name = token.strip_prefix('@')?;
    machine_slug(name)
}

/// Lowercase slug if `name` is a machine name: a letter, then letters,
/// digits, `_`, or `-`.
pub(crate) fn machine_slug(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Canonical opener info: `sase` or `sase @name`.
pub(crate) fn canonical_opener_info(machine: Option<&str>) -> String {
    match machine {
        Some(name) => format!("sase @{name}"),
        None => "sase".to_owned(),
    }
}

/// A fence with `machine` where its opener says `@auto`. Every other byte
/// stays. `None` when the opener says anything else.
pub(crate) fn place_machine(fence: &str, machine: &str) -> Option<String> {
    let opener = fence.lines().next()?.trim_end();
    let at = opener.rfind('@')?;
    let info = &opener[opener.rfind(['`', '~'])? + 1..];
    (parse_sase_opener(info).machine() == Some(AUTO_MACHINE)).then(|| {
        let (before, after) = (&fence[..=at], &fence[opener.len()..]);
        format!("{before}{machine}{after}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_sase_is_valid_in_any_case() {
        for info in ["sase", "SASE", " SaSe\t", "sase\t"] {
            assert_eq!(
                parse_sase_opener(info),
                SaseOpener::Valid { machine: None },
                "{info:?}"
            );
        }
    }

    #[test]
    fn at_machine_is_canonical_lowercase() {
        assert_eq!(
            parse_sase_opener("sase @Apollo"),
            SaseOpener::Valid {
                machine: Some("apollo".into()),
            }
        );
        assert_eq!(
            parse_sase_opener("SASE  @athena_2\t"),
            SaseOpener::Valid {
                machine: Some("athena_2".into()),
            }
        );
        assert_eq!(
            parse_sase_opener("sase @apollo-box"),
            SaseOpener::Valid {
                machine: Some("apollo-box".into()),
            }
        );
    }

    #[test]
    fn extra_text_and_attr_form_are_invalid_sase() {
        for info in [
            "sase extra",
            "sase @apollo extra",
            "sase machine=apollo",
            "sase @",
            "sase @2apollo",
            "sase @apollo!",
            "sase apollo",
            "sase @@apollo",
        ] {
            assert_eq!(
                parse_sase_opener(info),
                SaseOpener::Invalid,
                "{info:?}"
            );
            assert!(is_sase_info(info), "{info:?}");
        }
    }

    #[test]
    fn other_languages_are_not_sase() {
        for info in ["", "rust", "sase-extra", "json extra", "sase@apollo"] {
            assert_eq!(
                parse_sase_opener(info),
                SaseOpener::NotSase,
                "{info:?}"
            );
            assert!(!is_sase_info(info), "{info:?}");
        }
    }

    #[test]
    fn a_machine_takes_the_place_of_auto_and_of_nothing_else() {
        let place = |fence: &str| place_machine(fence, "apollo");
        for (fence, placed) in [
            ("```sase @auto\n\t```", "```sase @apollo\n\t```"),
            (
                "~~~~  SASE   @Auto \t\r\n@auto ```\r\n~~~~\r\n",
                "~~~~  SASE   @apollo \t\r\n@auto ```\r\n~~~~\r\n",
            ),
        ] {
            assert_eq!(place(fence).as_deref(), Some(placed));
        }
        for fence in [
            "```sase\n@auto\n```",
            "```sase @athena\n```",
            "```sase @auto now\n```",
            "```text @auto\n```",
            "",
        ] {
            assert_eq!(place(fence), None, "{fence:?}");
        }
    }

    #[test]
    fn canonical_info_is_lowercase() {
        assert_eq!(canonical_opener_info(None), "sase");
        assert_eq!(canonical_opener_info(Some("apollo")), "sase @apollo");
    }
}
