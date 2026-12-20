//! YouTube metadata ladder: oEmbed floor, zero-config watch-page probe,
//! optional Data API v3, all through the SSRF-guarded `fetch` seam.
//!
//! Tier 1 (`oEmbed`) fails closed: no title, or HTTP 401/403/404, is
//! `UnsupportedContent`. Timeouts, 408/429/5xx are retryable transport
//! failures. Tiers 2-4 fail open with exactly one warning each; the
//! dossier still files on the oEmbed floor.

use std::{fs, path::Path};

use serde_json::Value;

use super::super::fetch::{
    fetch_url_no_redirect_capped, fetch_url_same_host_capped,
    http_status_is_retryable,
};
use super::{InputForm, VideoFormat, YoutubeChapter, YoutubeMetadata};

/// Caps matching the plan: oEmbed 3s/64KiB, shorts 5s, watch 8s,
/// Data API 5s, thumbnails 5s.
pub(crate) const OEMBED_MAX_TIME_SECS: u64 = 3;
pub(crate) const OEMBED_MAX_BYTES: u64 = 64 * 1024;
pub(crate) const SHORTS_MAX_TIME_SECS: u64 = 5;
pub(crate) const WATCH_MAX_TIME_SECS: u64 = 8;
pub(crate) const API_MAX_TIME_SECS: u64 = 5;
pub(crate) const PAGE_MAX_BYTES: u64 = 5 * 1024 * 1024;
pub(crate) const SHORTS_BODY_MAX_BYTES: u64 = 5 * 1024 * 1024;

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
    let fetched = fetch_url_same_host_capped(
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
    let fetched = fetch_url_no_redirect_capped(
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
    let fetched = fetch_url_same_host_capped(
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
    page.publish_date = find_publish_date(&value);
    let (handle, channel_url) = find_channel(&value);
    page.channel_handle = handle;
    page.channel_url = channel_url;
    page.description = find_description(&value);
    let (chapters, source) =
        super::chapters::chapters_from_initial_data(&value);
    page.chapters = chapters;
    page.chapters_source = source;
    page.duration_seconds =
        find_watch_duration(&value).or_else(|| find_length_seconds(&text));
    Some(page)
}

fn find_publish_date(value: &Value) -> Option<String> {
    if let Some(date) = find_date_text(value) {
        return Some(date);
    }
    find_any_date_shaped_text(value)
}

fn find_date_text(value: &Value) -> Option<String> {
    match value {
        Value::Array(items) => items.iter().find_map(find_date_text),
        Value::Object(map) => {
            if let Some(date_obj) = map.get("dateText")
                && let Some(candidate) = date_text_content(date_obj)
                && let Some(date) =
                    normalize_date(&strip_date_prefix(&candidate))
            {
                return Some(date);
            }
            map.values().find_map(find_date_text)
        }
        _ => None,
    }
}

fn date_text_content(value: &Value) -> Option<String> {
    if let Some(simple) = value.get("simpleText").and_then(Value::as_str) {
        return Some(simple.to_string());
    }
    if let Some(runs) = value.get("runs").and_then(Value::as_array) {
        let joined: String = runs
            .iter()
            .filter_map(|run| run.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        if !joined.trim().is_empty() {
            return Some(joined);
        }
    }
    if let Some(s) = value.as_str() {
        return Some(s.to_string());
    }
    None
}

fn strip_date_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    for prefix in ["Premiered ", "Streamed live on ", "Published on "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn find_any_date_shaped_text(value: &Value) -> Option<String> {
    match value {
        Value::Array(items) => items.iter().find_map(find_any_date_shaped_text),
        Value::Object(map) => {
            for (key, child) in map {
                if (key == "simpleText" || key == "text")
                    && let Some(s) = child.as_str()
                    && let Some(date) = normalize_date(s)
                {
                    return Some(date);
                }
                if let Some(date) = find_any_date_shaped_text(child) {
                    return Some(date);
                }
            }
            None
        }
        _ => None,
    }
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
    if let Some(handle) = find_preferred_channel(value) {
        let url = format!("https://www.youtube.com/{handle}");
        return (Some(handle), Some(url));
    }
    if let Some(handle) = find_any_channel(value) {
        let url = format!("https://www.youtube.com/{handle}");
        return (Some(handle), Some(url));
    }
    (None, None)
}

fn normalize_handle(raw: &str) -> Option<String> {
    let stripped = raw.strip_prefix("/@")?;
    let handle = stripped.split('/').next().unwrap_or("").trim();
    (!handle.is_empty()).then(|| format!("@{handle}"))
}

fn find_preferred_channel(value: &Value) -> Option<String> {
    match value {
        Value::Array(items) => items.iter().find_map(find_preferred_channel),
        Value::Object(map) => {
            for key in ["videoSecondaryInfoRenderer", "videoOwnerRenderer"] {
                if let Some(sub) = map.get(key)
                    && let Some(handle) = find_any_channel(sub)
                {
                    return Some(handle);
                }
            }
            map.values().find_map(find_preferred_channel)
        }
        _ => None,
    }
}

fn find_any_channel(value: &Value) -> Option<String> {
    match value {
        Value::Array(items) => items.iter().find_map(find_any_channel),
        Value::Object(map) => {
            if let Some(url) =
                map.get("canonicalBaseUrl").and_then(Value::as_str)
                && let Some(handle) = normalize_handle(url)
            {
                return Some(handle);
            }
            map.values().find_map(find_any_channel)
        }
        _ => None,
    }
}

fn find_description(value: &Value) -> Option<String> {
    match value {
        Value::Array(items) => items.iter().find_map(find_description),
        Value::Object(map) => {
            if let Some(attributed) = map.get("attributedDescription") {
                if let Some(content) =
                    attributed.get("content").and_then(Value::as_str)
                {
                    let trimmed = content.trim().to_string();
                    if !trimmed.is_empty() {
                        return Some(trimmed);
                    }
                }
                // Still search inside when the direct content is empty.
                if let Some(found) = find_description(attributed) {
                    return Some(found);
                }
            }
            map.values().find_map(find_description)
        }
        _ => None,
    }
}

fn find_watch_duration(value: &Value) -> Option<u32> {
    match value {
        Value::Array(items) => items.iter().find_map(find_watch_duration),
        Value::Object(map) => {
            if let Some(raw) = map.get("lengthSeconds") {
                let parsed = if let Some(s) = raw.as_str() {
                    s.trim().parse::<u32>().ok().filter(|n| *n > 0)
                } else if let Some(n) = raw.as_u64() {
                    u32::try_from(n).ok().filter(|n| *n > 0)
                } else {
                    None
                };
                if let Some(seconds) = parsed {
                    return Some(seconds);
                }
            }
            map.values().find_map(find_watch_duration)
        }
        _ => None,
    }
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
    let fetched = fetch_url_same_host_capped(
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
    input_form: InputForm,
    enrich_auto: bool,
    api_key: Option<&str>,
    shared_at_seconds: Option<u32>,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Result<(YoutubeMetadata, Vec<String>), YoutubeError> {
    fetch_youtube_with_oembed(
        video_id,
        input_form,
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
    input_form: InputForm,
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
        video_format: match input_form {
            InputForm::Short => VideoFormat::Short,
            InputForm::Watch => VideoFormat::Standard,
        },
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
    // Tier 2: shorts probe + watch page. A successful probe overrides the
    // input-form default; a failed probe keeps it.
    match probe_shorts(video_id, scratch, progress) {
        Some((format, seconds)) => {
            metadata.video_format = format;
            if metadata.duration_seconds.is_none() {
                metadata.duration_seconds = seconds;
            }
        }
        None => warnings.push(match input_form {
            InputForm::Short => {
                "YouTube Short probe failed; keeping Short format from the /shorts/ URL"
                    .to_string()
            }
            InputForm::Watch => {
                "YouTube Short probe failed; filing as a standard video".to_string()
            }
        }),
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
    use super::super::{test_support::FakeYoutube, InputForm};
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
            InputForm::Watch,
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
            InputForm::Watch,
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

    #[test]
    fn shorts_303_redirect_classifies_standard_without_watch_fetch() {
        let fake = FakeYoutube::new();
        fake.serve_shorts_redirect(
            ID,
            "https://www.youtube.com/watch?v=CikQoscoTsQ",
        );
        // No watch fixture: a following fetch would 404 and fail open.
        let probed =
            probe_shorts(ID, &fake.scratch("redirect"), None).expect("probe");
        assert_eq!(probed.0, VideoFormat::Standard);
        assert_eq!(probed.1, None);
    }

    #[test]
    fn cross_host_redirects_are_rejected() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        fake.serve_url_redirect(
            &oembed_url(ID),
            "https://evil.example/watch?v=CikQoscoTsQ",
        );
        assert!(fetch_oembed(ID, &fake.scratch("xhost-oembed"), None).is_err());

        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        fake.serve_shorts(ID, 303, "");
        fake.serve_url_redirect(
            &watch_url(ID),
            "https://evil.example/watch?v=CikQoscoTsQ",
        );
        let (metadata, _) = fetch_youtube(
            ID,
            InputForm::Watch,
            true,
            None,
            None,
            &fake.scratch("xhost-watch"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.metadata_tier, "oembed");

        let fake = FakeYoutube::new();
        fake.serve_url_redirect(
            &data_api_url(ID, "key"),
            "https://evil.example/api",
        );
        assert!(fetch_data_api(ID, "key", &fake.scratch("xhost-api"), None)
            .is_none());
    }

    #[test]
    fn explicit_shorts_input_form_survives_failed_probe_and_no_enrich() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        // No shorts or watch fixtures: probe fails open.
        let (metadata, warnings) = fetch_youtube(
            ID,
            InputForm::Short,
            true,
            None,
            None,
            &fake.scratch("short-fail-open"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.video_format, VideoFormat::Short);
        assert!(warnings.iter().any(|w| w.contains("keeping Short")));

        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        let (metadata, warnings) = fetch_youtube(
            ID,
            InputForm::Short,
            false,
            None,
            None,
            &fake.scratch("short-no-enrich"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.video_format, VideoFormat::Short);
        assert!(warnings.is_empty());
    }

    #[test]
    fn large_html_payloads_parse_cleanly() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        let big_shorts = format!(
            r#"<html>"lengthSeconds":"45",{}</html>"#,
            "x".repeat(1_400_000)
        );
        fake.serve_shorts(ID, 200, &big_shorts);
        let probed =
            probe_shorts(ID, &fake.scratch("big-shorts"), None).expect("probe");
        assert_eq!(probed.0, VideoFormat::Short);

        let big_watch = format!(
            "<html><script>var ytInitialData = {{\"metadata\":{{\"contents\":[{{\"simpleText\":\"Jul 1, 2026\"}}]}},\"padding\":\"{}\"}};</script></html>",
            "y".repeat(1_400_000)
        );
        fake.serve_watch(ID, 200, &big_watch);
        let (metadata, _) = fetch_youtube(
            ID,
            InputForm::Watch,
            true,
            None,
            None,
            &fake.scratch("big-watch"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.published.as_deref(), Some("2026-07-01"));
    }

    #[test]
    fn real_markers_map_chapters_dates_handles_and_durations() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        fake.serve_shorts(ID, 303, "");
        let body = r#"<html><script>var ytInitialData = {"contents":{"playerOverlays":{"markersMap":[{"key":"DESCRIPTION_CHAPTERS","value":{"chapters":[{"chapterRenderer":{"title":{"simpleText":"Intro 🎬"},"timeRangeStartMillis":0}},{"chapterRenderer":{"title":{"runs":[{"text":"Middle"}]},"timeRangeStartMillis":"20000"}},{"chapterRenderer":{"title":{"simpleText":"End"},"timeRangeStartMillis":45000}}]}}]}},"videoSecondaryInfoRenderer":{"owner":{"videoOwnerRenderer":{"title":{"runs":[{"text":"DB"}]},"navigationEndpoint":{"commandMetadata":{"webCommandMetadata":{"url":"/@dagr8vireactz/shorts"}},"canonicalBaseUrl":"/@dagr8vireactz/shorts"}}},"dateText":{"simpleText":"Premiered Jul 1, 2026"}},"attributedDescription":{"content":"Hello"},"lengthSeconds":"45"};</script><script>lengthSeconds":"99"</script></html>"#;
        fake.serve_watch(ID, 200, body);
        let (metadata, _) = fetch_youtube(
            ID,
            InputForm::Watch,
            true,
            None,
            None,
            &fake.scratch("markers"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.chapters.len(), 3);
        assert_eq!(metadata.chapters[1].start_secs, 20);
        assert_eq!(metadata.chapters[1].title, "Middle");
        assert_eq!(metadata.chapters_source, "description");
        assert_eq!(metadata.published.as_deref(), Some("2026-07-01"));
        assert_eq!(metadata.channel_handle.as_deref(), Some("@dagr8vireactz"));
        assert_eq!(metadata.duration_seconds, Some(45));
    }

    #[test]
    fn watch_html_length_seconds_fallback_survives_login_gated() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        fake.serve_shorts(ID, 303, "");
        fake.serve_watch(
            ID,
            200,
            r#"<html><script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"LOGIN_REQUIRED"}};</script><script>var ytInitialData = {"contents":{}};</script>lengthSeconds":"83"</html>"#,
        );
        let (metadata, _) = fetch_youtube(
            ID,
            InputForm::Watch,
            true,
            None,
            None,
            &fake.scratch("fallback-duration"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.duration_seconds, Some(83));
    }

    #[test]
    fn auto_chapters_fallback_parses_macro_markers() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        fake.serve_shorts(ID, 303, "");
        let body = r#"<html><script>var ytInitialData = {"contents":{"markersMap":[{"key":"AUTO_CHAPTERS","value":{"chapters":[{"macroMarkersListItemRenderer":{"title":{"simpleText":"Hot"},"timeDescription":{"simpleText":"1:23"}}},{"macroMarkersListItemRenderer":{"title":{"simpleText":"Cold"},"timeDescription":{"simpleText":"2:34"}}}]}}]}};</script></html>"#;
        fake.serve_watch(ID, 200, body);
        let (metadata, _) = fetch_youtube(
            ID,
            InputForm::Watch,
            true,
            None,
            None,
            &fake.scratch("auto"),
            None,
        )
        .expect("ladder");
        assert_eq!(metadata.chapters_source, "auto");
        assert_eq!(metadata.chapters.len(), 2);
        assert_eq!(metadata.chapters[0].start_secs, 83);
    }
}
