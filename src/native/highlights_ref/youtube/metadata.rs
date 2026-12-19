//! YouTube metadata ladder: oEmbed floor, zero-config watch-page probe,
//! optional Data API v3, all through the SSRF-guarded `fetch` seam.
//!
//! Tier 1 (`oEmbed`) fails closed: no title, or HTTP 401/403/404, is
//! `UnsupportedContent`. Timeouts, 408/429/5xx are retryable transport
//! failures. Tiers 2-4 fail open with exactly one warning each; the
//! dossier still files on the oEmbed floor.

use std::{fs, path::Path};

use serde_json::Value;

use super::super::fetch::{fetch_url_capped, http_status_is_retryable};
use super::{VideoFormat, YoutubeChapter, YoutubeMetadata};

/// Caps matching the plan: oEmbed 3s/64KiB, shorts 5s, watch 8s,
/// Data API 5s, thumbnails 5s.
pub(crate) const OEMBED_MAX_TIME_SECS: u64 = 3;
pub(crate) const OEMBED_MAX_BYTES: u64 = 64 * 1024;
pub(crate) const SHORTS_MAX_TIME_SECS: u64 = 5;
pub(crate) const WATCH_MAX_TIME_SECS: u64 = 8;
pub(crate) const API_MAX_TIME_SECS: u64 = 5;
pub(crate) const PAGE_MAX_BYTES: u64 = 1024 * 1024;
pub(crate) const SHORTS_BODY_MAX_BYTES: u64 = 256 * 1024;

/// Why the ladder produced no metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum YoutubeError {
    UnsupportedContent { video_id: String, detail: String },
    HttpStatus { video_id: String, status: u16 },
    Fetch { video_id: String, message: String },
}

impl YoutubeError {
    pub(crate) fn render(&self) -> String {
        match self {
            Self::UnsupportedContent { video_id, detail } => {
                format!(
                    "YouTube returned no video metadata for {video_id} ({detail})\n\
                     hint: copy the video's ordinary share link; private, deleted, \
                     or age-gated videos cannot file"
                )
            }
            Self::HttpStatus { video_id, status } => {
                format!(
                    "YouTube answered HTTP {status} for video {video_id}\n\
                     hint: retry later"
                )
            }
            Self::Fetch { video_id, message } => {
                format!("could not fetch YouTube video {video_id}: {message}")
            }
        }
    }
}

/// The tier that filled the dossier facts, recorded in `video.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MetadataTier {
    Oembed,
    WatchPage,
    DataApi,
}

impl MetadataTier {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Oembed => "oembed",
            Self::WatchPage => "yt_initial_data",
            Self::DataApi => "data_api_v3",
        }
    }
}

/// The oEmbed floor for one video.
#[derive(Debug, Clone)]
pub(crate) struct OembedFloor {
    pub(crate) title: String,
    pub(crate) author_name: Option<String>,
    pub(crate) author_url: Option<String>,
    pub(crate) thumbnail_url: Option<String>,
}

pub(crate) fn oembed_url(video_id: &str) -> String {
    format!(
        "https://www.youtube.com/oembed?format=json&url=https://www.youtube.com/watch?v={video_id}"
    )
}

pub(crate) fn shorts_url(video_id: &str) -> String {
    format!("https://www.youtube.com/shorts/{video_id}")
}

pub(crate) fn watch_url(video_id: &str) -> String {
    format!("https://www.youtube.com/watch?v={video_id}")
}

pub(crate) fn data_api_url(video_id: &str, key: &str) -> String {
    format!(
        "https://www.googleapis.com/youtube/v3/videos?part=snippet,contentDetails&id={video_id}&key={key}"
    )
}

/// Fetch the oEmbed floor. Fails closed on missing title or 401/403/404.
pub(crate) fn fetch_oembed(
    video_id: &str,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Result<OembedFloor, YoutubeError> {
    let dest = scratch.join("youtube-oembed.json");
    let fetched = fetch_url_capped(
        &oembed_url(video_id),
        &dest,
        OEMBED_MAX_TIME_SECS,
        OEMBED_MAX_BYTES,
        progress,
    )
    .map_err(|error| YoutubeError::Fetch {
        video_id: video_id.to_string(),
        message: error.message().to_string(),
    })?;
    if fetched.status == 401 || fetched.status == 403 || fetched.status == 404 {
        return Err(YoutubeError::UnsupportedContent {
            video_id: video_id.to_string(),
            detail: format!("oEmbed answered HTTP {}", fetched.status),
        });
    }
    if fetched.status != 200 {
        if http_status_is_retryable(fetched.status) {
            return Err(YoutubeError::HttpStatus {
                video_id: video_id.to_string(),
                status: fetched.status,
            });
        }
        return Err(YoutubeError::UnsupportedContent {
            video_id: video_id.to_string(),
            detail: format!("oEmbed answered HTTP {}", fetched.status),
        });
    }
    let body = fs::read(&dest).map_err(|error| YoutubeError::Fetch {
        video_id: video_id.to_string(),
        message: format!("read oEmbed body: {error}"),
    })?;
    parse_oembed_body(video_id, &body)
}

fn parse_oembed_body(
    video_id: &str,
    body: &[u8],
) -> Result<OembedFloor, YoutubeError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| {
        YoutubeError::UnsupportedContent {
            video_id: video_id.to_string(),
            detail: "oEmbed returned invalid JSON".to_string(),
        }
    })?;
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .ok_or_else(|| YoutubeError::UnsupportedContent {
            video_id: video_id.to_string(),
            detail: "oEmbed returned no title".to_string(),
        })?
        .to_string();
    Ok(OembedFloor {
        title,
        author_name: value
            .get("author_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        author_url: value
            .get("author_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(str::to_string),
        thumbnail_url: value
            .get("thumbnail_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(str::to_string),
    })
}

/// Standalone Tier 1 title fetch for `gkeep` verification reuse.
pub(crate) fn oembed_title(
    video_id: &str,
    scratch: &Path,
) -> Result<OembedFloor, YoutubeError> {
    fetch_oembed(video_id, scratch, None)
}

/// Non-redirecting `/shorts/<ID>` probe: `200` proves Short (with
/// `lengthSeconds` when present), `303` proves standard video immediately.
pub(crate) fn probe_shorts(
    video_id: &str,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Option<(VideoFormat, Option<u32>)> {
    let dest = scratch.join("youtube-shorts.html");
    let fetched = fetch_url_capped(
        &shorts_url(video_id),
        &dest,
        SHORTS_MAX_TIME_SECS,
        SHORTS_BODY_MAX_BYTES,
        progress,
    )
    .ok()?;
    if fetched.status == 303 {
        return Some((VideoFormat::Standard, None));
    }
    if fetched.status != 200 {
        return None;
    }
    let body = fs::read(&dest).ok()?;
    let text = String::from_utf8_lossy(&body);
    // `lengthSeconds":"45"` appears in the embedded player config.
    // Absent means Short with unknown duration.
    let seconds = find_length_seconds(&text);
    Some((VideoFormat::Short, seconds))
}

fn find_length_seconds(text: &str) -> Option<u32> {
    let marker = "lengthSeconds\":\"";
    let start = text.find(marker)? + marker.len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    rest[..end]
        .parse::<u32>()
        .ok()
        .filter(|seconds| *seconds > 0)
}

/// The zero-config watch-page probe: `ytInitialData` JSON for publish
/// date, channel handle, description, and chapters. Never uses
/// `ytInitialPlayerResponse` (bot-gated). `None` on any failure; the
/// caller files open with one warning.
#[derive(Debug, Clone, Default)]
pub(crate) struct WatchPage {
    pub(crate) publish_date: Option<String>,
    pub(crate) channel_handle: Option<String>,
    pub(crate) channel_url: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) chapters: Vec<YoutubeChapter>,
    pub(crate) chapters_source: Option<String>,
    pub(crate) duration_seconds: Option<u32>,
}

pub(crate) fn fetch_watch_page(
    video_id: &str,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Option<WatchPage> {
    let dest = scratch.join("youtube-watch.html");
    let fetched = fetch_url_capped(
        &watch_url(video_id),
        &dest,
        WATCH_MAX_TIME_SECS,
        PAGE_MAX_BYTES,
        progress,
    )
    .ok()?;
    if fetched.status != 200 {
        return None;
    }
    let body = fs::read(&dest).ok()?;
    parse_watch_page(&body)
}

fn parse_watch_page(body: &[u8]) -> Option<WatchPage> {
    let text = String::from_utf8_lossy(body);
    let marker = "var ytInitialData = ";
    let start = text.find(marker)? + marker.len();
    let rest = &text[start..];
    let end = rest.find("</script>")?;
    let mut json_text = rest[..end].trim().to_string();
    if let Some(stripped) = json_text.strip_suffix(';') {
        json_text = stripped.to_string();
    }
    let value: Value = serde_json::from_str(&json_text).ok()?;
    let mut page = WatchPage::default();
    // Publish date: first YYYY-MM-DD in dateText runs.
    page.publish_date = find_publish_date(&value);
    let (handle, channel_url) = find_channel(&value);
    page.channel_handle = handle;
    page.channel_url = channel_url;
    page.description = find_description(&value);
    let (chapters, source) =
        super::chapters::chapters_from_initial_data(&value);
    page.chapters = chapters;
    page.chapters_source = source;
    page.duration_seconds = find_watch_duration(&value);
    Some(page)
}

fn find_publish_date(value: &Value) -> Option<String> {
    // Walk serialized text for `"dateText":{"simpleText":"Jul 1, 2026"}`.
    let text = value.to_string();
    for marker in ["\"simpleText\":\"", "\"text\":\""] {
        let mut search = text.as_str();
        while let Some(pos) = search.find(marker) {
            search = &search[pos + marker.len()..];
            let end = search.find('"').unwrap_or(0);
            let candidate = &search[..end];
            if let Some(date) = normalize_date(candidate) {
                return Some(date);
            }
        }
    }
    None
}

fn normalize_date(raw: &str) -> Option<String> {
    let raw = raw.trim();
    // Already ISO.
    if raw.len() >= 10
        && raw.as_bytes()[4] == b'-'
        && raw.as_bytes()[7] == b'-'
        && chrono::NaiveDate::parse_from_str(&raw[..10], "%Y-%m-%d").is_ok()
    {
        return Some(raw[..10].to_string());
    }
    // "Jul 1, 2026" / "July 1, 2026".
    for format in ["%b %d, %Y", "%B %d, %Y"] {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, format) {
            return Some(date.format("%Y-%m-%d").to_string());
        }
    }
    None
}

fn find_channel(value: &Value) -> (Option<String>, Option<String>) {
    let text = value.to_string();
    // `"canonicalBaseUrl":"/@handle"` is the stable channel signal.
    let mut handle = None;
    let mut search = text.as_str();
    while let Some(pos) = search.find("\"canonicalBaseUrl\":\"") {
        search = &search[pos + "\"canonicalBaseUrl\":\"".len()..];
        let end = search.find('"').unwrap_or(0);
        let candidate = &search[..end];
        if let Some(stripped) = candidate.strip_prefix("/@")
            && !stripped.is_empty()
        {
            handle = Some(format!("@{stripped}"));
            break;
        }
    }
    let url = handle
        .as_ref()
        .map(|handle| format!("https://www.youtube.com/{handle}"));
    (handle, url)
}

fn find_description(value: &Value) -> Option<String> {
    // `attributedDescription.content` holds the full description.
    let text = value.to_string();
    let marker = "\"attributedDescription\":{\"content\":\"";
    let start = text.find(marker)? + marker.len();
    let rest = &text[start..];
    // JSON-escaped content: decode up to the closing quote.
    let mut escaped = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                escaped.push('\\');
                escaped.push(next);
            }
            continue;
        }
        if ch == '"' {
            break;
        }
        escaped.push(ch);
    }
    let decoded: String =
        serde_json::from_str(&format!("\"{escaped}\"")).ok()?;
    let trimmed = decoded.trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn find_watch_duration(value: &Value) -> Option<u32> {
    let text = value.to_string();
    find_length_seconds(&text)
}

/// Optional Data API v3: ISO-8601 duration, publishedAt, channel facts,
/// full description. `None` on any failure (fail open under
/// `zero_config`; the caller decides fail-closed under `require_api_key`,
/// which this epic does not implement).
#[derive(Debug, Clone, Default)]
pub(crate) struct ApiFacts {
    pub(crate) duration_seconds: Option<u32>,
    pub(crate) published: Option<String>,
    pub(crate) channel_title: Option<String>,
    pub(crate) description: Option<String>,
}

pub(crate) fn fetch_data_api(
    video_id: &str,
    api_key: &str,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Option<ApiFacts> {
    let dest = scratch.join("youtube-api.json");
    let fetched = fetch_url_capped(
        &data_api_url(video_id, api_key),
        &dest,
        API_MAX_TIME_SECS,
        OEMBED_MAX_BYTES,
        progress,
    )
    .ok()?;
    if fetched.status != 200 {
        return None;
    }
    let body = fs::read(&dest).ok()?;
    parse_data_api(&body)
}

fn parse_data_api(body: &[u8]) -> Option<ApiFacts> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let item = value.get("items")?.as_array()?.first()?;
    let snippet = item.get("snippet")?;
    let details = item.get("contentDetails")?;
    let mut facts = ApiFacts::default();
    if let Some(duration) = details
        .get("duration")
        .and_then(Value::as_str)
        .and_then(super::parse_iso8601_seconds)
    {
        facts.duration_seconds = Some(duration);
    }
    if let Some(published) = snippet
        .get("publishedAt")
        .and_then(Value::as_str)
        .and_then(|raw| raw.get(..10))
    {
        facts.published = Some(published.to_string());
    }
    if let Some(title) = snippet
        .get("channelTitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
    {
        facts.channel_title = Some(title.to_string());
    }
    if let Some(description) = snippet
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|description| !description.is_empty())
    {
        facts.description = Some(description.to_string());
    }
    Some(facts)
}

/// Climb the ladder for one video. Tier 1 fails closed; Tiers 2-4 fail
/// open with one warning each. `api_key` is `None` when unconfigured.
#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_youtube(
    video_id: &str,
    enrich_auto: bool,
    api_key: Option<&str>,
    shared_at_seconds: Option<u32>,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Result<(YoutubeMetadata, Vec<String>), YoutubeError> {
    fetch_youtube_with_oembed(
        video_id,
        enrich_auto,
        api_key,
        shared_at_seconds,
        scratch,
        progress,
        None,
    )
}

/// Climb the ladder for one video, reusing a pre-fetched `oEmbed` floor
/// when provided (e.g. from Google Keep titled-video verification).
#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_youtube_with_oembed(
    video_id: &str,
    enrich_auto: bool,
    api_key: Option<&str>,
    shared_at_seconds: Option<u32>,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
    prefetched_oembed: Option<&OembedFloor>,
) -> Result<(YoutubeMetadata, Vec<String>), YoutubeError> {
    let floor = match prefetched_oembed {
        Some(floor) => floor.clone(),
        None => fetch_oembed(video_id, scratch, progress)?,
    };
    let mut warnings = Vec::new();
    let mut metadata = YoutubeMetadata {
        video_id: video_id.to_string(),
        title: super::clean_video_title(&floor.title),
        original_title: floor.title.clone(),
        channel: floor.author_name.clone(),
        channel_url: floor.author_url.clone(),
        channel_handle: None,
        published: None,
        duration_seconds: None,
        video_format: VideoFormat::Standard,
        shared_at_seconds,
        description: String::new(),
        chapters: Vec::new(),
        chapters_source: "none".to_string(),
        thumbnail_url: floor.thumbnail_url.clone(),
        metadata_tier: MetadataTier::Oembed.as_str().to_string(),
    };
    if !enrich_auto {
        return Ok((metadata, warnings));
    }
    // Tier 2: shorts probe + watch page.
    match probe_shorts(video_id, scratch, progress) {
        Some((format, seconds)) => {
            metadata.video_format = format;
            if metadata.duration_seconds.is_none() {
                metadata.duration_seconds = seconds;
            }
        }
        None => warnings.push(
            "YouTube Short probe failed; filing as a standard video"
                .to_string(),
        ),
    }
    match fetch_watch_page(video_id, scratch, progress) {
        Some(page) => {
            metadata.metadata_tier =
                MetadataTier::WatchPage.as_str().to_string();
            if page
                .channel_handle
                .as_ref()
                .is_some_and(|handle| !handle.is_empty())
            {
                metadata.channel_handle = page.channel_handle.clone();
            }
            if metadata.channel_url.is_none() {
                metadata.channel_url = page.channel_url.clone();
            }
            metadata.published = page.publish_date.clone();
            if metadata.duration_seconds.is_none() {
                metadata.duration_seconds = page.duration_seconds;
            }
            if let Some(description) = page.description {
                metadata.description = description;
            }
            if !page.chapters.is_empty() {
                metadata.chapters = page.chapters;
                metadata.chapters_source = page
                    .chapters_source
                    .unwrap_or_else(|| "description".to_string());
            }
        }
        None => warnings.push(
            "YouTube watch page was unavailable; filing with oEmbed facts only"
                .to_string(),
        ),
    }
    // Tier 3: Data API v3 when a key is configured.
    if let Some(key) = api_key.filter(|key| !key.is_empty()) {
        match fetch_data_api(video_id, key, scratch, progress) {
            Some(facts) => {
                metadata.metadata_tier =
                    MetadataTier::DataApi.as_str().to_string();
                if metadata.duration_seconds.is_none() {
                    metadata.duration_seconds = facts.duration_seconds;
                }
                if metadata.published.is_none() {
                    metadata.published = facts.published;
                }
                if metadata.channel.is_none() {
                    metadata.channel = facts.channel_title;
                }
                if metadata.description.is_empty()
                    && let Some(description) = facts.description
                {
                    metadata.description = description;
                }
            }
            None => warnings.push(
                "YouTube Data API v3 was unavailable; filing with page facts"
                    .to_string(),
            ),
        }
    }
    Ok((metadata, warnings))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::FakeYoutube;
    use super::*;

    const ID: &str = "CikQoscoTsQ";

    #[test]
    fn oembed_floor_parses_and_rejects_without_title() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"  Goku  #shorts ","author_name":"DB","author_url":"https://www.youtube.com/@db","thumbnail_url":"https://i.ytimg.com/vi/CikQoscoTsQ/hqdefault.jpg"}"#);
        let floor =
            fetch_oembed(ID, &fake.scratch("floor"), None).expect("floor");
        assert_eq!(floor.title, "Goku  #shorts");
        assert_eq!(floor.author_name.as_deref(), Some("DB"));

        let failing = FakeYoutube::new();
        failing.serve_oembed(ID, 200, r#"{"author_name":"DB"}"#);
        assert!(matches!(
            fetch_oembed(ID, &failing.scratch("missing"), None),
            Err(YoutubeError::UnsupportedContent { .. })
        ));

        let gone = FakeYoutube::new();
        gone.serve_oembed(ID, 404, "");
        assert!(matches!(
            fetch_oembed(ID, &gone.scratch("gone"), None),
            Err(YoutubeError::UnsupportedContent { .. })
        ));

        let limited = FakeYoutube::new();
        limited.serve_oembed(ID, 429, "");
        assert!(matches!(
            fetch_oembed(ID, &limited.scratch("limited"), None),
            Err(YoutubeError::HttpStatus { status: 429, .. })
        ));
    }

    #[test]
    fn shorts_probe_maps_200_to_short_and_303_to_standard() {
        let short = FakeYoutube::new();
        short.serve_shorts(ID, 200, r#"<html>"lengthSeconds":"45","#);
        let probed =
            probe_shorts(ID, &short.scratch("short"), None).expect("probe");
        assert_eq!(probed.0, VideoFormat::Short);
        assert_eq!(probed.1, Some(45));

        let standard = FakeYoutube::new();
        standard.serve_shorts(ID, 303, "");
        let probed =
            probe_shorts(ID, &standard.scratch("std"), None).expect("probe");
        assert_eq!(probed.0, VideoFormat::Standard);
    }

    #[test]
    fn data_api_parses_iso8601_and_facts() {
        let fake = FakeYoutube::new();
        fake.serve_api(
            ID,
            200,
            r#"{"items":[{"snippet":{"publishedAt":"2026-12-17T00:00:00Z","channelTitle":"DB","description":"Full desc"},"contentDetails":{"duration":"PT2H27M"}}]}"#,
        );
        let facts = fetch_data_api(ID, "key", &fake.scratch("api"), None)
            .expect("facts");
        assert_eq!(facts.duration_seconds, Some(8820));
        assert_eq!(facts.published.as_deref(), Some("2026-12-17"));
    }

    #[test]
    fn watch_page_succeeds_while_player_is_login_gated() {
        // `ytInitialPlayerResponse: LOGIN_REQUIRED` must not block the
        // zero-config ladder when `ytInitialData` still parses.
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        fake.serve_shorts(ID, 303, "");
        fake.serve_watch(
            ID,
            200,
            r#"<html><script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"LOGIN_REQUIRED"}};</script><script>var ytInitialData = {"contents":{},"metadata":{"contents":[{"simpleText":"Jul 1, 2026"}]},"attributedDescription":{"content":"Hello"}};</script></html>"#,
        );
        let (metadata, _) = fetch_youtube(
            ID,
            true,
            None,
            None,
            &fake.scratch("login-gated"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.metadata_tier, "yt_initial_data");
        assert_eq!(metadata.published.as_deref(), Some("2026-07-01"));
        assert_eq!(metadata.description, "Hello");
    }

    #[test]
    fn ladder_fails_open_on_tier2_without_a_key() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        // No shorts or watch fixtures: both Tier 2 surfaces miss.
        let (metadata, warnings) = fetch_youtube(
            ID,
            true,
            None,
            Some(83),
            &fake.scratch("ladder"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.title, "Goku");
        assert_eq!(metadata.shared_at_seconds, Some(83));
        assert!(!warnings.is_empty(), "{warnings:?}");
        assert_eq!(metadata.metadata_tier, "oembed");
    }
}
