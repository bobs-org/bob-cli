//! Audible first-party chapter metadata, fail open.
//!
//! [`fetch_chapters`] reads
//! `https://api.<host>/1.0/content/<ASIN>/metadata?response_groups=chapter_info`
//! and flattens its chapter list. A part entry (a nested `chapters`
//! array, or a short `Part …` divider) gets role [`ChapterRole::Part`]
//! and its children get [`ChapterRole::Chapter`]. `Opening Credits`
//! and front excerpts get [`ChapterRole::Front`]; `End Credits` and
//! publisher excerpts or previews get [`ChapterRole::Back`]. Chapter
//! counts exclude front, back, and part rows.
//!
//! Any failure or timeout yields no chapters plus exactly one warning,
//! and with `highlights.audible.chapters: off` no request is made at
//! all.

use std::{fs, path::Path};

use serde_json::Value;

use super::super::fetch::{fetch_url_capped, FetchError};
use super::{content_url, JSON_MAX_BYTES};
use crate::native::books::{classify_role, ClassifyHints};
use crate::native::config::AudibleChapters;
use crate::native::highlights_ref::podcast::clean_line;

pub(crate) use crate::native::books::ChapterRole;

/// One flattened chapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AudioChapter {
    pub(crate) start_ms: u64,
    pub(crate) length_ms: u64,
    pub(crate) title: String,
    pub(crate) role: ChapterRole,
}

/// Fetch first-party chapters for one book: the chapters plus the one
/// warning to print, or no warning when chapters loaded (or are off).
/// Any failure yields no chapters and exactly one warning.
pub(crate) fn fetch_chapters(
    api_host: &str,
    asin: &str,
    scratch: &Path,
    chapters: AudibleChapters,
    progress: Option<&dyn Fn(&str)>,
) -> (Vec<AudioChapter>, Option<String>) {
    if chapters == AudibleChapters::Off {
        return (Vec::new(), None);
    }
    let url = content_url(api_host, asin);
    let failed = |reason: String| {
        (Vec::new(), Some(format!("chapters unavailable: {reason}")))
    };
    let fetched = match fetch_url_capped(
        &url,
        &scratch.join("audible-chapters.json"),
        super::FETCH_MAX_TIME_SECS,
        JSON_MAX_BYTES,
        progress,
    ) {
        Ok(fetched) => fetched,
        Err(error) => return failed(error_message(&error)),
    };
    if fetched.status != 200 {
        let host = api_host.to_string();
        return failed(format!("HTTP {} from {host}", fetched.status));
    }
    let Some(body) = read_lossy(&fetched.path) else {
        return failed("unreadable chapter metadata".to_string());
    };
    match parse_chapters(&body) {
        Some(chapters) => (chapters, None),
        None => failed("unreadable chapter metadata".to_string()),
    }
}

fn error_message(error: &FetchError) -> String {
    error.message().to_string()
}

fn read_lossy(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// Flatten the chapter list of a chapter-info body: a part entry's
/// children become chapters of their own. `None` when the body names
/// no chapter list at all. Titles are trimmed; empty titles are
/// dropped.
fn parse_chapters(body: &str) -> Option<Vec<AudioChapter>> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let entries = parsed
        .get("content_metadata")?
        .get("chapter_info")?
        .get("chapters")?
        .as_array()?;
    let mut flat: Vec<RawChapter> = Vec::new();
    for entry in entries {
        flatten_entry(entry, &mut flat);
    }
    if flat.is_empty() {
        return Some(Vec::new());
    }
    let total = flat.len();
    let chapters = flat
        .into_iter()
        .enumerate()
        .filter_map(|(index, raw)| {
            let title = clean_line(&raw.title)?;
            Some(AudioChapter {
                start_ms: raw.start_ms,
                length_ms: raw.length_ms,
                role: classify_role(
                    &title,
                    ClassifyHints {
                        nested: raw.nested,
                        length_ms: Some(raw.length_ms),
                        index,
                        total,
                    },
                ),
                title,
            })
        })
        .collect();
    Some(chapters)
}

/// One entry before role classification.
struct RawChapter {
    start_ms: u64,
    length_ms: u64,
    title: String,
    /// Whether the entry carried nested children (a part divider).
    nested: bool,
}

/// Flatten one entry: an entry with nested children is a part
/// divider, and its children become entries of their own.
fn flatten_entry(entry: &Value, flat: &mut Vec<RawChapter>) {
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
            });
            for child in children {
                flatten_entry(child, flat);
            }
        }
        _ => flat.push(RawChapter {
            start_ms,
            length_ms,
            title,
            nested: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::FakeAudible;
    use super::*;

    const ASIN: &str = "1250834384";

    fn content_url_for(asin: &str) -> String {
        super::super::content_url("api.audible.com", asin)
    }

    fn serve_chapters(fake: &FakeAudible, fixture: &str, status: u16) {
        fake.serve_url(
            &content_url_for(ASIN),
            status,
            "application/json",
            &std::fs::read(FakeAudible::fixture(fixture))
                .expect("read fixture"),
        );
    }

    #[test]
    fn live_chapters_parse_with_roles() {
        let fake = FakeAudible::new();
        serve_chapters(&fake, "chapters_four_thousand_weeks.json", 200);
        let scratch = fake.scratch("chapters");
        let (chapters, warning) = fetch_chapters(
            "api.audible.com",
            ASIN,
            &scratch,
            AudibleChapters::Auto,
            None,
        );

        assert_eq!(warning, None);
        assert_eq!(chapters.len(), 22);
        assert_eq!(chapters[0].role, ChapterRole::Front);
        assert_eq!(chapters[0].title, "Opening Credits");
        assert_eq!(
            chapters[2],
            AudioChapter {
                start_ms: 1124262,
                length_ms: 4000,
                title: "Part I: Choosing to Choose".to_string(),
                role: ChapterRole::Part,
            }
        );
        assert_eq!(chapters[20].role, ChapterRole::Back);
        assert_eq!(chapters[20].title, "Excerpt");
        assert_eq!(chapters[21].role, ChapterRole::Back);
        let story = chapters
            .iter()
            .filter(|chapter| chapter.role.is_story())
            .count();
        assert_eq!(story, 17);
        assert_eq!(ChapterRole::Chapter.as_str(), "chapter");
    }

    #[test]
    fn nested_parts_flatten_with_tab_cleanup() {
        let fake = FakeAudible::new();
        fake.serve_url(
            &content_url_for(ASIN),
            200,
            "application/json",
            &std::fs::read(FakeAudible::fixture("chapters_multipart.json"))
                .expect("read fixture"),
        );
        let scratch = fake.scratch("multipart");
        let (chapters, warning) = fetch_chapters(
            "api.audible.com",
            ASIN,
            &scratch,
            AudibleChapters::Auto,
            None,
        );

        assert_eq!(warning, None);
        let roles: Vec<ChapterRole> =
            chapters.iter().map(|chapter| chapter.role).collect();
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
        // The trailing tab is trimmed.
        assert_eq!(chapters[2].title, "Chapter 1");
        assert_eq!(chapters[4].title, "Free Preview");
    }

    #[test]
    fn failure_is_exactly_one_warning() {
        let fake = FakeAudible::new();
        fake.fail_url(&content_url_for(ASIN), 28);
        let scratch = fake.scratch("failure");
        let (chapters, warning) = fetch_chapters(
            "api.audible.com",
            ASIN,
            &scratch,
            AudibleChapters::Auto,
            None,
        );

        assert!(chapters.is_empty());
        let warning = warning.expect("one warning");
        assert!(warning.starts_with("chapters unavailable: "), "{warning}");
    }

    #[test]
    fn http_status_is_exactly_one_warning() {
        let fake = FakeAudible::new();
        fake.serve_url(&content_url_for(ASIN), 503, "text/html", b"down");
        let scratch = fake.scratch("status");
        let (chapters, warning) = fetch_chapters(
            "api.audible.com",
            ASIN,
            &scratch,
            AudibleChapters::Auto,
            None,
        );

        assert!(chapters.is_empty());
        assert_eq!(
            warning.as_deref(),
            Some("chapters unavailable: HTTP 503 from api.audible.com")
        );
    }

    #[test]
    fn off_makes_no_request() {
        let fake = FakeAudible::new();
        let scratch = fake.scratch("off");
        let (chapters, warning) = fetch_chapters(
            "api.audible.com",
            ASIN,
            &scratch,
            AudibleChapters::Off,
            None,
        );

        assert!(chapters.is_empty());
        assert_eq!(warning, None);
        assert!(fake.requests().is_empty());
    }
}
