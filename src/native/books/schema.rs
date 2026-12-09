//! `chapters.json` version 1: write-once outline document.

use serde::{Deserialize, Serialize};

use super::outline::{
    is_confident, BookOutline, ChapterRole, OutlineEntry, OutlineSource,
};

/// Persisted chapters.json document (version 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ChaptersFile {
    pub(crate) version: u32,
    pub(crate) source: OutlineSource,
    pub(crate) entries: Vec<OutlineEntry>,
}

pub(crate) const CHAPTERS_VERSION: u32 = 1;

pub(crate) fn chapters_file_from_outline(
    outline: &BookOutline,
) -> ChaptersFile {
    ChaptersFile {
        version: CHAPTERS_VERSION,
        source: outline.source,
        entries: outline.entries.clone(),
    }
}

/// Restore a live outline from a persisted chapters.json. Birth writes
/// this file; this phase only round-trips it in tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn outline_from_chapters_file(
    file: ChaptersFile,
) -> Result<BookOutline, String> {
    if file.version != CHAPTERS_VERSION {
        return Err(format!(
            "chapters.json version {} is not supported (want {CHAPTERS_VERSION})",
            file.version
        ));
    }
    let mut ids = std::collections::BTreeSet::new();
    for entry in &file.entries {
        match (entry.role, entry.block_id.as_deref()) {
            (ChapterRole::Chapter, Some(id)) => {
                if !safe_block_id(id) {
                    return Err(format!(
                        "chapters.json has unsafe task ID `{id}`"
                    ));
                }
                if !ids.insert(id) {
                    return Err(format!(
                        "chapters.json has duplicate task ID `{id}`"
                    ));
                }
            }
            (ChapterRole::Chapter, None) => {
                return Err(format!(
                    "chapters.json chapter `{}` has no task ID",
                    entry.title
                ));
            }
            (_, Some(id)) => {
                return Err(format!(
                    "chapters.json non-task row `{}` has task ID `{id}`",
                    entry.title
                ));
            }
            (_, None) => {}
        }
    }
    if file.source == OutlineSource::None && !file.entries.is_empty() {
        return Err(
            "chapters.json source `none` cannot contain entries".to_string()
        );
    }
    let confident = is_confident(file.source, &file.entries);
    Ok(BookOutline {
        source: file.source,
        entries: file.entries,
        confident,
    })
}

/// Deterministic schema-v1 bytes for immutable storage. An unconfident
/// candidate keeps its source provenance but never persists task IDs.
pub(crate) fn serialize_effective_chapters(
    outline: &BookOutline,
) -> Result<Vec<u8>, String> {
    let effective = if is_confident(outline.source, &outline.entries) {
        outline.clone()
    } else {
        BookOutline::new(outline.source, Vec::new())
    };
    let file = chapters_file_from_outline(&effective);
    outline_from_chapters_file(file.clone())?;
    let mut bytes = serde_json::to_vec_pretty(&file)
        .map_err(|error| format!("serialize chapters.json: {error}"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn safe_block_id(id: &str) -> bool {
    !id.is_empty()
        && id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
        })
        && !id.starts_with('-')
        && !id.ends_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::books::outline::{ChapterRole, Length, Locator};

    #[test]
    fn chapters_json_round_trips() {
        let outline = BookOutline::new(
            OutlineSource::Audible,
            vec![
                OutlineEntry {
                    block_id: None,
                    title: "Opening Credits".to_string(),
                    display_title: "Opening Credits".to_string(),
                    role: ChapterRole::Front,
                    level: 1,
                    part: None,
                    locator: Some(Locator::AudioMs { value: 0 }),
                    length: Some(Length::Minutes { value: 0 }),
                },
                OutlineEntry {
                    block_id: None,
                    title: "1. The Limit-Embracing Life".to_string(),
                    display_title: "1. The Limit-Embracing Life".to_string(),
                    role: ChapterRole::Chapter,
                    level: 1,
                    part: Some("Part I: Choosing to Choose".to_string()),
                    locator: Some(Locator::AudioMs { value: 1_128_262 }),
                    length: Some(Length::Minutes { value: 30 }),
                },
            ],
        );
        let file = chapters_file_from_outline(&outline);
        let json = serde_json::to_string_pretty(&file).expect("serialize");
        assert!(json.contains("\"version\": 1"));
        assert!(json.contains("\"source\": \"audible\""));
        assert!(json.contains("\"kind\": \"audio_ms\""));
        assert!(json.contains("\"block_id\": \"ch-01\""));
        let parsed: ChaptersFile =
            serde_json::from_str(&json).expect("deserialize");
        let restored = outline_from_chapters_file(parsed).expect("restore");
        assert_eq!(restored.source, outline.source);
        assert_eq!(restored.entries, outline.entries);
        assert_eq!(restored.confident, outline.confident);
    }

    #[test]
    fn unknown_version_refuses() {
        let json = r#"{"version":2,"source":"authored","entries":[]}"#;
        let parsed: ChaptersFile =
            serde_json::from_str(json).expect("deserialize");
        let error = outline_from_chapters_file(parsed).expect_err("refuse");
        assert!(error.contains("version 2"), "{error}");
    }
}
