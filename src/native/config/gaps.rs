use std::path::Path;

use super::{ConfigError, RawConfig};

/// Longest gap-note offer threshold, in whole minutes.
pub(crate) const MAX_NOTE_PROMPT_MINUTES: u16 = 240;
/// Shortest gap-note offer threshold, in whole minutes.
pub(crate) const MIN_NOTE_PROMPT_MINUTES: u16 = 1;
/// Offer threshold when `gaps.note_prompt` is unset: gaps of at least
/// fifteen minutes earn an offer.
pub(crate) const DEFAULT_NOTE_PROMPT_MINUTES: u16 = 15;

/// Minimum settled-gap (or open-tail) length that earns a Gap Note offer.
/// `Off` disables offers; `-u` and `noteworthy` then fall back to the
/// five-minute numbering rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotePrompt {
    /// Offer on gaps of at least this many minutes (1–240).
    Minutes(u16),
    /// Never offer.
    Off,
}

impl NotePrompt {
    /// Threshold minutes, or `None` when offers are off.
    pub(crate) fn minutes(self) -> Option<u16> {
        match self {
            Self::Minutes(minutes) => Some(minutes),
            Self::Off => None,
        }
    }
}

/// `gaps:` configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GapsConfig {
    pub(crate) note_prompt: NotePrompt,
    /// When false, writers insert no new empty bullets; an explicit
    /// `bob gaps sync` still prunes childless ones. Default true.
    pub(crate) track_empty: bool,
}

impl Default for GapsConfig {
    fn default() -> Self {
        Self {
            note_prompt: NotePrompt::default(),
            track_empty: true,
        }
    }
}

impl Default for NotePrompt {
    fn default() -> Self {
        Self::Minutes(DEFAULT_NOTE_PROMPT_MINUTES)
    }
}

pub(crate) fn load_gaps_config(path: &Path) -> Result<GapsConfig, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(GapsConfig::default());
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_gaps_config(&text, path)
}

pub(crate) fn parse_gaps_config(
    text: &str,
    path: &Path,
) -> Result<GapsConfig, ConfigError> {
    let config: RawConfig = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;
    let path_display = path.display();
    let Some(value) = config.gaps else {
        return Ok(GapsConfig::default());
    };
    if value.is_null() {
        return Ok(GapsConfig::default());
    }
    let serde_yaml::Value::Mapping(mapping) = value else {
        return Err(ConfigError::Invalid(format!(
            "gaps in {path_display} must be a mapping"
        )));
    };
    let note_prompt = match mapping
        .get(serde_yaml::Value::String("note_prompt".into()))
    {
        None | Some(serde_yaml::Value::Null) => NotePrompt::default(),
        // YAML 1.1 spells `off` as a boolean; accept both spellings.
        Some(serde_yaml::Value::Bool(false)) => NotePrompt::Off,
        Some(serde_yaml::Value::Number(number)) => {
            let minutes = number.as_u64().ok_or_else(|| {
                ConfigError::Invalid(format!(
                    "gaps.note_prompt in {path_display} must be 1-240 minutes or off (got {number})"
                ))
            })?;
            if !(MIN_NOTE_PROMPT_MINUTES as u64
                ..=MAX_NOTE_PROMPT_MINUTES as u64)
                .contains(&minutes)
            {
                return Err(ConfigError::Invalid(format!(
                    "gaps.note_prompt in {path_display} must be 1-240 minutes or off (got {minutes})"
                )));
            }
            NotePrompt::Minutes(minutes as u16)
        }
        Some(serde_yaml::Value::String(raw)) => match raw.trim() {
            "off" => NotePrompt::Off,
            other => {
                return Err(ConfigError::Invalid(format!(
                    "gaps.note_prompt in {path_display} must be 1-240 minutes or off (got {other:?})"
                )));
            }
        },
        Some(other) => {
            return Err(ConfigError::Invalid(format!(
                "gaps.note_prompt in {path_display} must be 1-240 minutes or off (got {})",
                serde_yaml::to_string(other).unwrap_or_default().trim()
            )));
        }
    };
    let track_empty = match mapping
        .get(serde_yaml::Value::String("track_empty".into()))
    {
        None | Some(serde_yaml::Value::Null) => true,
        Some(serde_yaml::Value::Bool(value)) => *value,
        Some(other) => {
            return Err(ConfigError::Invalid(format!(
                "gaps.track_empty in {path_display} must be true or false (got {})",
                serde_yaml::to_string(other).unwrap_or_default().trim()
            )));
        }
    };
    Ok(GapsConfig {
        note_prompt,
        track_empty,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<GapsConfig, ConfigError> {
        parse_gaps_config(text, Path::new("config.yml"))
    }

    #[test]
    fn defaults_when_missing() {
        let config = parse("timezone: UTC\n").expect("missing gaps");
        assert_eq!(config, GapsConfig::default());
        assert_eq!(config.note_prompt.minutes(), Some(15));
        assert!(config.track_empty);
    }

    #[test]
    fn accepts_track_empty_bool() {
        assert!(
            parse("gaps:\n  track_empty: true\n")
                .expect("true")
                .track_empty
        );
        assert!(
            !parse("gaps:\n  track_empty: false\n")
                .expect("false")
                .track_empty
        );
    }

    #[test]
    fn rejects_invalid_track_empty() {
        let error = parse("gaps:\n  track_empty: banner\n")
            .expect_err("invalid track_empty");
        assert!(error.to_string().contains("gaps.track_empty"), "{error}");
    }

    #[test]
    fn accepts_minutes_and_off() {
        assert_eq!(
            parse("gaps:\n  note_prompt: 30\n")
                .expect("minutes")
                .note_prompt,
            NotePrompt::Minutes(30)
        );
        assert_eq!(
            parse("gaps:\n  note_prompt: off\n")
                .expect("off")
                .note_prompt,
            NotePrompt::Off
        );
    }

    #[test]
    fn rejects_out_of_range_and_unknown_values() {
        for text in [
            "gaps:\n  note_prompt: 0\n",
            "gaps:\n  note_prompt: 241\n",
            "gaps:\n  note_prompt: banner\n",
        ] {
            let error = parse(text).expect_err("invalid note_prompt");
            assert!(error.to_string().contains("gaps.note_prompt"), "{error}");
        }
        let error =
            parse("gaps: [note_prompt]\n").expect_err("non-mapping gaps");
        assert!(error.to_string().contains("gaps"), "{error}");
    }
}
