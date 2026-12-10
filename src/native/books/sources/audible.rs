//! Audible `chapter_info` and persisted `audible.json` outline source.
//!
//! Works offline from the saved snapshot. Live create reuses the same
//! parser on the already-fetched chapter-info body.

use serde_json::Value;

use crate::native::books::outline::{
    classify_role, clean_title, display_title_for, is_closing_unit,
    minutes_from_ms, BookOutline, ChapterRole, ClassifyHints, Length, Locator,
    OutlineEntry, OutlineSource,
};

/// Build an outline from a live chapter-info API body or a persisted
/// `audible.json` snapshot. `None` when the body names no chapter list.
pub(crate) fn from_json(body: &str) -> Option<BookOutline> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    from_value(&parsed)
}

/// Build an outline from already-parsed JSON.
pub(crate) fn from_value(parsed: &Value) -> Option<BookOutline> {
    let entries = chapter_array(parsed)?;
    let mut flat: Vec<RawChapter> = Vec::new();
    for entry in entries {
        flatten_entry(entry, &mut flat);
    }
    if flat.is_empty() {
        return Some(BookOutline::new(OutlineSource::Audible, Vec::new()));
    }
    let total = flat.len();
    let mut current_part = None;
    let mut outline_entries = Vec::new();
    for (index, raw) in flat.into_iter().enumerate() {
        let Some(title) = clean_title(&raw.title) else {
            continue;
        };
        let role = classify_role(
            &title,
            ClassifyHints {
                nested: raw.nested,
                length_ms: Some(raw.length_ms),
                index,
                total,
            },
        );
        if role == ChapterRole::Part {
            current_part = Some(title.clone());
        }
        // A top-level closing unit ends the current flat part; a unit
        // truly nested under a part keeps its part.
        let closing = role == ChapterRole::Chapter
            && !raw.nested
            && raw.level <= 1
            && is_closing_unit(&title);
        if closing {
            current_part = None;
        }
        let part = if role == ChapterRole::Chapter && !closing {
            current_part.clone()
        } else {
            None
        };
        outline_entries.push(OutlineEntry {
            block_id: None,
            display_title: display_title_for(&title),
            title,
            role,
            level: if closing || raw.nested || part.is_none() {
                1
            } else {
                raw.level
            },
            part,
            locator: Some(Locator::AudioMs {
                value: raw.start_ms,
            }),
            length: Some(Length::Minutes {
                value: minutes_from_ms(raw.length_ms),
            }),
        });
    }
    Some(BookOutline::new(OutlineSource::Audible, outline_entries))
}

struct RawChapter {
    start_ms: u64,
    length_ms: u64,
    title: String,
    nested: bool,
    level: u8,
}

fn chapter_array(parsed: &Value) -> Option<&Vec<Value>> {
    if let Some(array) = parsed
        .get("content_metadata")
        .and_then(|metadata| metadata.get("chapter_info"))
        .and_then(|info| info.get("chapters"))
        .and_then(Value::as_array)
    {
        return Some(array);
    }
    if let Some(array) = parsed
        .get("chapters")
        .and_then(|chapters| chapters.get("chapters").or(Some(chapters)))
        .and_then(Value::as_array)
    {
        return Some(array);
    }
    parsed.as_array()
}

fn flatten_entry(entry: &Value, flat: &mut Vec<RawChapter>) {
    flatten_entry_at(entry, 1, flat);
}

fn flatten_entry_at(entry: &Value, level: u8, flat: &mut Vec<RawChapter>) {
    let title = entry
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let start_ms = entry
        .get("start_offset_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let length_ms = entry.get("length_ms").and_then(Value::as_u64).unwrap_or(0);
    let children = entry.get("chapters").and_then(Value::as_array);
    match children {
        Some(children) if !children.is_empty() => {
            flat.push(RawChapter {
                start_ms,
                length_ms,
                title,
                nested: true,
                level,
            });
            for child in children {
                flatten_entry_at(child, level.saturating_add(1), flat);
            }
        }
        _ => flat.push(RawChapter {
            start_ms,
            length_ms,
            title,
            nested: false,
            level,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audible")
            .join(name);
        fs::read_to_string(path).expect("read audible fixture")
    }

    #[test]
    fn live_four_thousand_weeks_is_seventeen_units() {
        let outline = from_json(&fixture("chapters_four_thousand_weeks.json"))
            .expect("parse");
        assert_eq!(outline.source, OutlineSource::Audible);
        assert!(outline.confident);
        assert_eq!(outline.story_count(), 17);
        assert_eq!(outline.entries.len(), 22);
        assert_eq!(outline.entries[0].role, ChapterRole::Front);
        assert_eq!(outline.entries[1].block_id.as_deref(), Some("ch-intro"));
        assert_eq!(outline.entries[3].block_id.as_deref(), Some("ch-01"));
        assert_eq!(outline.entries[19].display_title, "Appendix");
        assert_eq!(outline.entries[19].title, "Apendix");
        // Flat closing units end the part: the afterword and appendix
        // keep their IDs but carry no part.
        let afterword = outline
            .entries
            .iter()
            .find(|entry| entry.block_id.as_deref() == Some("ch-afterword"))
            .expect("afterword");
        assert_eq!(afterword.part, None);
        assert_eq!(afterword.level, 1);
        let appendix = outline
            .entries
            .iter()
            .find(|entry| entry.block_id.as_deref() == Some("ch-appendix"))
            .expect("appendix");
        assert_eq!(appendix.part, None);
        assert_eq!(appendix.level, 1);
        let human = crate::native::books::render_human(&outline);
        assert!(human.contains("Chapter outline: 17 chapters"));
        assert!(human.contains("^ch-intro"));
        assert!(human.contains("^ch-01"));
        assert!(human.contains("Appendix"));
    }

    #[test]
    fn snapshot_shape_parses_offline() {
        let live = fixture("chapters_four_thousand_weeks.json");
        let parsed: Value = serde_json::from_str(&live).expect("json");
        let chapter_info = parsed
            .get("content_metadata")
            .and_then(|metadata| metadata.get("chapter_info"))
            .cloned()
            .expect("chapter_info");
        let snapshot = serde_json::json!({
            "fetched_at": "2026-12-08T12:00:00Z",
            "catalog": null,
            "chapters": chapter_info,
        });
        let outline = from_value(&snapshot).expect("parse snapshot");
        assert_eq!(outline.story_count(), 17);
        assert_eq!(outline.entries[1].block_id.as_deref(), Some("ch-intro"));
    }

    #[test]
    fn nested_parts_flatten() {
        let outline =
            from_json(&fixture("chapters_multipart.json")).expect("parse");
        let roles: Vec<ChapterRole> =
            outline.entries.iter().map(|entry| entry.role).collect();
        assert_eq!(
            roles,
            vec![
                ChapterRole::Front,
                ChapterRole::Part,
                ChapterRole::Chapter,
                ChapterRole::Chapter,
                ChapterRole::Back,
                ChapterRole::Back,
            ]
        );
        assert_eq!(outline.entries[2].title, "Chapter 1");
    }
}
