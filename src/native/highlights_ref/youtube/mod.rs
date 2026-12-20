//! YouTube single-video grammar plus the bot-gate-resilient metadata
//! ladder ([`metadata`]), chapter extraction ([`chapters`]), and offline
//! dossier builder ([`dossier`]).
//!
//! Parsing never performs network I/O. A routable video is canonicalized to
//! `https://www.youtube.com/watch?v=<ID>`; share offsets remain separate so
//! they can be recorded on the reference or rendered as a copyable moment.

pub(crate) mod chapters;
pub(crate) mod dossier;
pub(crate) mod metadata;

use url::Url;

const VIDEO_ID_LEN: usize = 11;
const CANONICAL_ORIGIN: &str = "https://www.youtube.com";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputForm {
    Watch,
    Short,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct YouTubeVideo {
    pub(crate) id: String,
    pub(crate) input_form: InputForm,
    pub(crate) shared_at_seconds: Option<u32>,
    pub(crate) warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct YouTubeRefusal {
    pub(crate) message: String,
    pub(crate) hint: &'static str,
}

impl YouTubeRefusal {
    pub(crate) fn render(&self) -> String {
        format!("{}\nhint: {}", self.message, self.hint)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum YouTubeLink {
    Video(YouTubeVideo),
    Unsupported {
        #[allow(dead_code)]
        url: String,
        refusal: YouTubeRefusal,
    },
}

impl YouTubeLink {
    /// Parse YouTube hosts and links. `None` means another site; a known
    /// YouTube URL that does not name exactly one supported video is kept as
    /// `Unsupported` so URL routing never mistakes it for an article.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        let url = Url::parse(raw).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let host = url.host_str()?.to_ascii_lowercase();
        if !is_youtube_host(&host) {
            return None;
        }

        let unsupported =
            |reason: &'static str, hint: &'static str| Self::Unsupported {
                url: raw.to_string(),
                refusal: YouTubeRefusal {
                    message: reason.to_string(),
                    hint,
                },
            };
        if !url.username().is_empty() || url.password().is_some() {
            return Some(unsupported(
                "YouTube URLs with userinfo are not supported",
                "copy the video's ordinary share link",
            ));
        }
        if url.port().is_some() {
            return Some(unsupported(
                "YouTube URLs with non-default ports are not supported",
                "copy the video's ordinary share link",
            ));
        }

        if host == "music.youtube.com" || host.starts_with("music.") {
            return Some(unsupported(
                "YouTube Music links are not video references",
                "keep this as a task or share a video from youtube.com",
            ));
        }
        if host.ends_with(".youtube.com")
            && !matches!(host.as_str(), "www.youtube.com" | "m.youtube.com")
        {
            return Some(unsupported(
                "this YouTube subdomain is not a video share host",
                "copy the video's ordinary share link",
            ));
        }
        if host.ends_with(".youtube-nocookie.com")
            && host != "www.youtube-nocookie.com"
        {
            return Some(unsupported(
                "this YouTube embed subdomain is not supported",
                "copy the video's ordinary share link",
            ));
        }

        let (id, input_form) = if host == "youtu.be" {
            let segments = path_segments(&url);
            match segments.as_slice() {
                [id] => (Some((*id).to_string()), InputForm::Watch),
                _ => {
                    return Some(unsupported(
                        "not a single YouTube video link",
                        "copy one video's share link",
                    ));
                }
            }
        } else {
            let segments = path_segments(&url);
            if host == "youtube-nocookie.com"
                || host == "www.youtube-nocookie.com"
            {
                match segments.as_slice() {
                    ["embed", id] => {
                        (Some((*id).to_string()), InputForm::Watch)
                    }
                    _ => {
                        return Some(unsupported(
                            "not a supported YouTube video embed link",
                            "copy the video's ordinary share link",
                        ));
                    }
                }
            } else {
                match segments.as_slice() {
                    ["watch"] => {
                        let values: Vec<_> = url
                            .query_pairs()
                            .filter(|(name, _)| name == "v")
                            .map(|(_, value)| value.into_owned())
                            .collect();
                        let Some(first) = values.first() else {
                            return Some(unsupported(
                                "YouTube watch link has no video ID",
                                "copy the video's share link",
                            ));
                        };
                        if values.iter().any(|value| value != first) {
                            return Some(unsupported(
                                "YouTube watch link has conflicting video IDs",
                                "copy one video's share link",
                            ));
                        }
                        (Some(first.clone()), InputForm::Watch)
                    }
                    [form @ ("shorts" | "live" | "embed" | "v"), id] => {
                        let form = if *form == "shorts" {
                            InputForm::Short
                        } else {
                            InputForm::Watch
                        };
                        (Some((*id).to_string()), form)
                    }
                    _ => {
                        return Some(unsupported_youtube_path(raw, &url));
                    }
                }
            }
        };
        let Some(id) = id.filter(|id| valid_video_id(id)) else {
            return Some(unsupported(
                "YouTube video ID must be exactly 11 letters, digits, _ or -",
                "copy the video's complete share link",
            ));
        };
        let (shared_at_seconds, warning) = parse_shared_offset(&url);
        Some(Self::Video(YouTubeVideo {
            id,
            input_form,
            shared_at_seconds,
            warning,
        }))
    }

    pub(crate) fn video(&self) -> Option<&YouTubeVideo> {
        match self {
            Self::Video(video) => Some(video),
            Self::Unsupported { .. } => None,
        }
    }

    pub(crate) fn canonical_url(&self) -> Option<String> {
        self.video()
            .map(|video| format!("{CANONICAL_ORIGIN}/watch?v={}", video.id))
    }

    pub(crate) fn refusal(&self) -> Option<&YouTubeRefusal> {
        match self {
            Self::Video(_) => None,
            Self::Unsupported { refusal, .. } => Some(refusal),
        }
    }
}

/// `--listen` refusal for any YouTube TARGET.
pub(crate) fn listen_refusal() -> YouTubeRefusal {
    YouTubeRefusal {
        message: "--listen does not apply to YouTube videos: YouTube videos play on YouTube"
            .to_string(),
        hint: "drop -L; watch on YouTube",
    }
}

/// Refusal for a YouTube link among several create TARGETs.
pub(crate) fn collection_refusal(url: &str) -> YouTubeRefusal {
    YouTubeRefusal {
        message: format!("YouTube videos are captured one at a time: {url}"),
        hint: "run bob ref create once per video",
    }
}

/// Validate a single `bob ref create` TARGET when it names a YouTube host.
/// Returns `Ok(None)` when `raw` is not a YouTube link.
///
/// `-L` and non-video YouTube paths refuse with exit 2 before any capture or
/// network work. A supported video link keeps `raw` intact (including `?t=`)
/// so `youtube_route` and duplicate moment hints retain the shared offset.
pub(crate) fn prepare_create_target(
    raw: &str,
    listen: bool,
) -> super::Result<Option<String>> {
    let raw = raw.trim();
    let Some(link) = YouTubeLink::parse(raw) else {
        return Ok(None);
    };
    let usage = |refusal: &YouTubeRefusal| {
        super::CommandError::new(refusal.render()).with_exit_code(2)
    };
    if listen {
        return Err(usage(&listen_refusal()));
    }
    if let Some(refusal) = link.refusal() {
        return Err(usage(refusal));
    }
    Ok(Some(raw.to_string()))
}

pub(crate) fn is_youtube_host(host: &str) -> bool {
    host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtu.be"
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com")
}

fn path_segments(url: &Url) -> Vec<&str> {
    url.path_segments()
        .map(|segments| segments.filter(|part| !part.is_empty()).collect())
        .unwrap_or_default()
}

fn unsupported_youtube_path(raw: &str, url: &Url) -> YouTubeLink {
    let path = url.path().to_ascii_lowercase();
    let (message, hint) = if path.starts_with("/clip/") {
        (
            "YouTube clips are not single-video references",
            "copy the video link, not the clip",
        )
    } else if path.starts_with("/playlist")
        || url.query_pairs().any(|(key, _)| key == "list")
    {
        (
            "YouTube playlists are not single-video references",
            "copy one video's share link",
        )
    } else if path == "/results" {
        (
            "YouTube search results are not video references",
            "copy one video's share link",
        )
    } else if path.starts_with("/feed/") {
        (
            "YouTube feeds are not video references",
            "copy one video's share link",
        )
    } else if path == "/paid_memberships" {
        (
            "YouTube memberships are not video references",
            "copy one video's share link",
        )
    } else if path.starts_with("/@")
        || ["/channel/", "/c/", "/user/"]
            .iter()
            .any(|prefix| path.starts_with(prefix))
    {
        (
            "YouTube channel pages are not video references",
            "copy one video's share link",
        )
    } else {
        (
            "not a supported single-video YouTube URL",
            "copy one video's share link",
        )
    };
    YouTubeLink::Unsupported {
        url: raw.to_string(),
        refusal: YouTubeRefusal {
            message: message.to_string(),
            hint,
        },
    }
}

fn valid_video_id(id: &str) -> bool {
    id.len() == VIDEO_ID_LEN
        && id.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
        })
}

/// Canonical URL identity for a supported YouTube video.
pub(crate) fn canonical_entity_url(raw: &str) -> Option<String> {
    YouTubeLink::parse(raw)?.canonical_url()
}

/// Extract the case-preserved eleven-character ID from a `youtube:<ID>`
/// reference lookup query. The prefix is case-insensitive.
pub(crate) fn parse_youtube_query(raw: &str) -> Option<String> {
    let query = raw.trim();
    let id = query
        .get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case("youtube:"))
        .map(|_| &query[8..])?;
    valid_video_id(id).then(|| id.to_string())
}

/// The secondary stored identity key for a YouTube video URL.
pub(crate) fn youtube_key(id: &str) -> String {
    format!("youtube:{id}")
}

fn parse_shared_offset(url: &Url) -> (Option<u32>, Option<String>) {
    let mut raw_offsets: Vec<String> = url
        .query_pairs()
        .filter(|(name, _)| name == "t" || name == "start")
        .map(|(_, value)| value.into_owned())
        .collect();
    if let Some(fragment) = url.fragment()
        && let Some(value) = fragment.strip_prefix("t=")
    {
        raw_offsets.push(value.to_string());
    }
    if raw_offsets.is_empty() {
        return (None, None);
    }
    let parsed: Option<Vec<u32>> = raw_offsets
        .iter()
        .map(|value| parse_timestamp(value))
        .collect();
    let Some(parsed) = parsed else {
        return (
            None,
            Some("malformed YouTube timestamp was ignored".to_string()),
        );
    };
    if parsed.iter().any(|value| *value != parsed[0]) {
        return (
            None,
            Some("conflicting YouTube timestamps were ignored".to_string()),
        );
    }
    let value = parsed[0];
    ((value > 0).then_some(value), None)
}

fn parse_timestamp(raw: &str) -> Option<u32> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(seconds) = raw.strip_suffix('s')
        && seconds.bytes().all(|byte| byte.is_ascii_digit())
    {
        return seconds.parse().ok();
    }
    if raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return raw.parse().ok();
    }
    let bytes = raw.as_bytes();
    let mut cursor = 0;
    let mut total = 0u64;
    let mut previous_unit = 4u8;
    let mut found = false;
    while cursor < bytes.len() {
        let start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if start == cursor || cursor == bytes.len() {
            return None;
        }
        let value: u64 = raw[start..cursor].parse().ok()?;
        let (unit, multiplier) = match bytes[cursor] {
            b'h' => (3u8, 3600u64),
            b'm' => (2u8, 60u64),
            b's' => (1u8, 1u64),
            _ => return None,
        };
        if unit >= previous_unit {
            return None;
        }
        total = total.checked_add(value.checked_mul(multiplier)?)?;
        previous_unit = unit;
        cursor += 1;
        found = true;
    }
    if !found || total > u64::from(u32::MAX) {
        None
    } else {
        Some(total as u32)
    }
}

/// Normalize a YouTube/oEmbed title for display, removing trailing hashtag
/// spam while preserving hashtags that are part of the title itself.
pub(crate) fn clean_video_title(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut words: Vec<String> = collapsed
        .split(' ')
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    let mut removed: Vec<String> = Vec::new();
    while words.last().is_some_and(|word| is_hashtag(word)) {
        removed.push(words.pop().unwrap_or_default());
    }
    strip_glued_trailing_hashtags(&mut words, &mut removed);
    if !words.is_empty() {
        let joined = words.join(" ");
        if !joined.trim().is_empty() {
            return joined;
        }
    }
    removed.reverse();
    let title = removed
        .into_iter()
        .filter(|word| {
            !matches!(
                word.trim_start_matches('#').to_ascii_lowercase().as_str(),
                "shorts" | "shortvideo" | "ytshorts"
            )
        })
        .map(|word| word.trim_start_matches('#').to_string())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        "YouTube video".to_string()
    } else {
        title
    }
}

fn is_hashtag(word: &str) -> bool {
    word.strip_prefix('#').is_some_and(|body| {
        !body.is_empty()
            && body
                .chars()
                .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
    })
}

fn is_hashtag_body(body: &str) -> bool {
    !body.is_empty()
        && body
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
}

fn strip_one_glued_suffix(word: &str) -> Option<String> {
    let hash = word.rfind('#')?;
    let (prefix, suffix) = word.split_at(hash);
    let suffix = &suffix[1..];
    if suffix.is_empty() {
        return None;
    }
    if !is_hashtag_body(suffix) {
        return None;
    }
    if prefix.is_empty() {
        return Some(String::new());
    }
    let trimmed = prefix.trim_end_matches(['_', '-', ' ']).to_string();
    Some(trimmed)
}

fn strip_glued_trailing_hashtags(
    words: &mut Vec<String>,
    removed: &mut Vec<String>,
) {
    loop {
        while words.last().is_some_and(|word| is_hashtag(word)) {
            removed.push(words.pop().unwrap_or_default());
        }
        let Some(last) = words.last().cloned() else {
            break;
        };
        let Some(stripped) = strip_one_glued_suffix(&last) else {
            break;
        };
        if stripped == last {
            break;
        }
        if stripped.trim().is_empty() {
            words.pop();
            for part in last.split('#').skip(1) {
                if !part.trim().is_empty() {
                    removed.push(format!("#{}", part.trim()));
                }
            }
            continue;
        }
        *words.last_mut().unwrap_or(&mut String::new()) = stripped;
    }
}

/// Remove YouTube's common title suffix before comparing Keep titles.
pub(crate) fn strip_youtube_title_suffix(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed
        .get(..trimmed.len().saturating_sub(" - YouTube".len()))
        .filter(|prefix| {
            trimmed
                .get(prefix.len()..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(" - YouTube"))
        })
        .unwrap_or(trimmed)
        .trim()
}

/// Case- and punctuation-insensitive title key for Keep/oEmbed matching.
pub(crate) fn fold_title(raw: &str) -> String {
    clean_video_title(strip_youtube_title_suffix(raw))
        .chars()
        .flat_map(char::to_lowercase)
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Stable lowercase file stem for a video title.
pub(crate) fn video_stem(raw: &str) -> String {
    let title = clean_video_title(raw);
    let mut stem = String::new();
    let mut separator = false;
    for ch in title.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() {
            if separator && !stem.is_empty() {
                stem.push('_');
            }
            stem.push(ch);
            separator = false;
        } else {
            separator = true;
        }
        if stem.chars().count() >= 80 {
            break;
        }
    }
    while stem.ends_with('_') {
        stem.pop();
    }
    if stem.is_empty() {
        "youtube_video".to_string()
    } else {
        stem
    }
}

/// Human duration used on video rows and copy-moment hints.
pub(crate) fn format_duration_seconds(seconds: u32) -> String {
    if seconds < 60 {
        format!("{seconds} sec")
    } else {
        let minutes = seconds / 60;
        let hours = minutes / 60;
        let minutes = minutes % 60;
        if hours == 0 {
            format!("{minutes} min")
        } else {
            format!("{hours} h {minutes} min")
        }
    }
}

/// Human timestamp for a YouTube moment URL.
pub(crate) fn format_timestamp(seconds: u32) -> String {
    let total_seconds = seconds;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds / 60) % 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{}:{seconds:02}", total_seconds / 60)
    }
}

/// Ready-to-copy Markdown link for a shared YouTube video moment.
pub(crate) fn moment_markdown_link(video_id: &str, seconds: u32) -> String {
    format!(
        "[{}]({CANONICAL_ORIGIN}/watch?v={video_id}&t={seconds}s)",
        format_timestamp(seconds)
    )
}

pub(crate) fn listen_ignored_hint() -> &'static str {
    "YouTube videos play on YouTube · %l ignored"
}

/// Short vs standard video, from the `/shorts/<ID>` probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VideoFormat {
    Short,
    Standard,
}

impl VideoFormat {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Standard => "standard",
        }
    }
}

/// One video chapter: where it starts and what it is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct YoutubeChapter {
    pub(crate) start_secs: u32,
    pub(crate) title: String,
}

/// Everything the ladder learned about one video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct YoutubeMetadata {
    pub(crate) video_id: String,
    pub(crate) title: String,
    pub(crate) original_title: String,
    pub(crate) channel: Option<String>,
    pub(crate) channel_url: Option<String>,
    pub(crate) channel_handle: Option<String>,
    pub(crate) published: Option<String>,
    pub(crate) duration_seconds: Option<u32>,
    pub(crate) video_format: VideoFormat,
    pub(crate) shared_at_seconds: Option<u32>,
    pub(crate) description: String,
    pub(crate) chapters: Vec<YoutubeChapter>,
    pub(crate) chapters_source: String,
    pub(crate) thumbnail_url: Option<String>,
    pub(crate) metadata_tier: String,
}

/// Parse an ISO-8601 duration (`PT#H#M#S`) into whole seconds.
/// `None` for anything else.
pub(crate) fn parse_iso8601_seconds(raw: &str) -> Option<u32> {
    let rest = raw.strip_prefix("PT")?;
    if rest.is_empty() {
        return None;
    }
    let mut total: u64 = 0;
    let mut cursor = rest;
    let mut seen = false;
    for designator in ['H', 'M', 'S'] {
        if let Some(index) = cursor.find(designator) {
            let (number, after) = cursor.split_at(index);
            let value: u64 = number.parse().ok()?;
            total =
                total.checked_add(value.checked_mul(match designator {
                    'H' => 3600,
                    'M' => 60,
                    _ => 1,
                })?)?;
            seen = true;
            cursor = &after[1..];
        }
    }
    if !seen || !cursor.is_empty() || total > u64::from(u32::MAX) {
        None
    } else {
        Some(total as u32)
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A fake `curl` serving canned YouTube responses by exact URL. No
    //! test touches the network.

    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use crate::native::env::TestEnvGuard;

    /// One fake curl: oEmbed, shorts, watch, and API surfaces
    /// answer 404 until served.
    pub(crate) struct FakeYoutube {
        pub(crate) root: tempfile::TempDir,
        _guard: TestEnvGuard,
    }

    impl FakeYoutube {
        pub(crate) fn new() -> Self {
            let root = tempfile::tempdir().expect("fake curl root");
            let script = write_fake_curl(root.path());
            let guard = TestEnvGuard::set(&[
                ("FAKE_CURL_ROOT", Some(root.path().as_os_str())),
                (
                    super::super::fetch::ENV_CURL_OVERRIDE,
                    Some(script.as_os_str()),
                ),
                (
                    super::super::fetch::ENV_RESOLVE_OVERRIDE,
                    Some(std::ffi::OsStr::new("*=203.0.113.1")),
                ),
            ]);
            Self {
                root,
                _guard: guard,
            }
        }

        /// Serve the oEmbed floor for one video ID (JSON body).
        pub(crate) fn serve_oembed(
            &self,
            video_id: &str,
            status: u16,
            body: &str,
        ) {
            self.serve_url(
                &super::metadata::oembed_url(video_id),
                status,
                body.as_bytes(),
            );
        }

        /// Serve the `/shorts/<ID>` probe (HTML body).
        pub(crate) fn serve_shorts(
            &self,
            video_id: &str,
            status: u16,
            body: &str,
        ) {
            self.serve_url(
                &super::metadata::shorts_url(video_id),
                status,
                body.as_bytes(),
            );
        }

        /// Serve the watch page (HTML body).
        pub(crate) fn serve_watch(
            &self,
            video_id: &str,
            status: u16,
            body: &str,
        ) {
            self.serve_url(
                &super::metadata::watch_url(video_id),
                status,
                body.as_bytes(),
            );
        }

        /// Serve the Data API v3 response (JSON body).
        pub(crate) fn serve_api(
            &self,
            video_id: &str,
            status: u16,
            body: &str,
        ) {
            self.serve_url(
                &super::metadata::data_api_url(video_id, "key"),
                status,
                body.as_bytes(),
            );
        }

        fn serve_url(&self, url: &str, status: u16, body: &[u8]) {
            let surface = url_surface(url);
            let root = self.root.path();
            fs::write(
                root.join(format!("{surface}.status")),
                status.to_string(),
            )
            .expect("write fake status");
            fs::write(root.join(format!("{surface}.type")), "application/json")
                .expect("write fake type");
            fs::write(root.join(format!("{surface}.body")), body)
                .expect("write fake body");
        }

        /// Serve a redirect trailer for one URL: the fake curl emits
        /// `redirect` as its third trailer line.
        pub(crate) fn serve_redirect(&self, url: &str, redirect: &str) {
            let surface = url_surface(url);
            fs::write(
                self.root.path().join(format!("{surface}.redirect")),
                redirect,
            )
            .expect("write fake redirect");
        }

        /// Serve any URL as a `302` redirect to `location`.
        pub(crate) fn serve_url_redirect(&self, url: &str, location: &str) {
            self.serve_url(url, 302, b"");
            self.serve_redirect(url, location);
        }

        /// Serve the `/shorts/<ID>` probe as a `303` redirect.
        pub(crate) fn serve_shorts_redirect(
            &self,
            video_id: &str,
            location: &str,
        ) {
            self.serve_url(&super::metadata::shorts_url(video_id), 303, b"");
            self.serve_redirect(
                &super::metadata::shorts_url(video_id),
                location,
            );
        }

        pub(crate) fn scratch(&self, name: &str) -> PathBuf {
            let dir = self.root.path().join("scratch").join(name);
            fs::create_dir_all(&dir).expect("create scratch");
            dir
        }
    }

    pub(crate) fn url_surface(url: &str) -> String {
        let key: String = url
            .bytes()
            .map(|byte| {
                if byte.is_ascii_alphanumeric() {
                    byte as char
                } else {
                    '_'
                }
            })
            .collect();
        format!("url-{key}")
    }

    fn write_fake_curl(dir: &Path) -> PathBuf {
        let path = dir.join("fake-curl.sh");
        let script = r#"#!/bin/sh
ROOT="$FAKE_CURL_ROOT"
dest=""
url=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
  url="$arg"
done
key="url-$(printf '%s' "$url" | tr -c 'A-Za-z0-9' '_')"
if [ -f "$ROOT/$key.status" ] || [ -f "$ROOT/$key.exit" ]; then
  surface="$key"
else
  surface="missing"
fi
if [ -f "$ROOT/$surface.exit" ]; then
  printf 'curl: fake failure\n' >&2
  exit "$(cat "$ROOT/$surface.exit")"
fi
status=404
type="text/html"
redirect=""
if [ -f "$ROOT/$surface.status" ]; then status="$(cat "$ROOT/$surface.status")"; fi
if [ -f "$ROOT/$surface.type" ]; then type="$(cat "$ROOT/$surface.type")"; fi
if [ -f "$ROOT/$surface.redirect" ]; then redirect="$(cat "$ROOT/$surface.redirect")"; fi
if [ -f "$ROOT/$surface.body" ]; then cp "$ROOT/$surface.body" "$dest"; else : > "$dest"; fi
printf '%s\n%s\n%s\n' "$status" "$type" "$redirect"
"#;
        crate::native::test_stub::write_executable_stub(&path, script);
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_supported_video_forms_and_canonicalizes_identity() {
        let id = "CikQoscoTsQ";
        for raw in [
            format!(
                "https://youtube.com/watch?v={id}&list=PLx&index=2&si=share"
            ),
            format!("https://www.youtube.com/watch?feature=share&v={id}"),
            format!("https://m.youtube.com/watch?v={id}"),
            format!("https://youtu.be/{id}?si=share"),
            format!("https://youtube.com/shorts/{id}"),
            format!("https://youtube.com/live/{id}"),
            format!("https://youtube.com/embed/{id}"),
            format!("https://youtube.com/v/{id}"),
            format!("https://youtube-nocookie.com/embed/{id}"),
        ] {
            let link = YouTubeLink::parse(&raw).expect("YouTube host");
            assert_eq!(
                link.canonical_url(),
                Some(format!("https://www.youtube.com/watch?v={id}")),
                "{raw}"
            );
        }
        let short =
            YouTubeLink::parse(&format!("https://youtube.com/shorts/{id}"))
                .expect("short link");
        assert_eq!(short.video().unwrap().input_form, InputForm::Short);
    }

    #[test]
    fn parses_offsets_and_warns_without_rejecting_video() {
        let id = "CikQoscoTsQ";
        for (suffix, expected) in [
            ("?t=83", Some(83)),
            ("?t=83s", Some(83)),
            ("?t=1m23s", Some(83)),
            ("?start=1h2m3s", Some(3723)),
            ("#t=83s", Some(83)),
            ("?t=0", None),
        ] {
            let link =
                YouTubeLink::parse(&format!("https://youtu.be/{id}{suffix}"))
                    .expect("YouTube URL");
            assert_eq!(
                link.video().unwrap().shared_at_seconds,
                expected,
                "{suffix}"
            );
            assert!(link.video().unwrap().warning.is_none(), "{suffix}");
        }
        for suffix in ["?t=wat", "?t=2m1h", "?t=4294967296", "?t=4&t=5"] {
            let link =
                YouTubeLink::parse(&format!("https://youtu.be/{id}{suffix}"))
                    .expect("YouTube URL");
            assert_eq!(
                link.video().unwrap().shared_at_seconds,
                None,
                "{suffix}"
            );
            assert!(link.video().unwrap().warning.is_some(), "{suffix}");
        }
    }

    #[test]
    fn rejects_ambiguous_ids_and_explains_non_video_paths() {
        let id = "CikQoscoTsQ";
        for raw in [
            format!("https://youtube.com/watch?v={id}&v=Abcdefghijk"),
            format!("https://youtube.com/watch?v={}", &id[..10]),
            format!("https://youtube.com/watch?v={id}@evil.example"),
            format!("https://youtube.com:8443/watch?v={id}"),
        ] {
            assert!(
                YouTubeLink::parse(&raw).unwrap().video().is_none(),
                "{raw}"
            );
        }
        let clip = YouTubeLink::parse("https://youtube.com/clip/xyz").unwrap();
        assert_eq!(
            clip.refusal().unwrap().hint,
            "copy the video link, not the clip"
        );
        for raw in [
            "https://youtube.com/@creator",
            "https://youtube.com/channel/UC123",
            "https://youtube.com/playlist?list=PLx",
            "https://youtube.com/results?search_query=x",
            "https://youtube.com/feed/subscriptions",
            "https://youtube.com/paid_memberships",
            "https://music.youtube.com/watch?v=CikQoscoTsQ",
        ] {
            assert!(
                YouTubeLink::parse(raw).unwrap().video().is_none(),
                "{raw}"
            );
        }
    }

    #[test]
    fn title_helpers_remove_hashtag_tails_and_format_values() {
        assert_eq!(
            clean_video_title(" Alan’s   TV #goku #shorts "),
            "Alan’s TV"
        );
        assert_eq!(
            clean_video_title("#shorts #ytshorts #goku #saitama"),
            "goku saitama"
        );
        assert_eq!(
            clean_video_title(
                "Goku vs one punch#shorts #shortvideo  #goku  #saitama"
            ),
            "Goku vs one punch"
        );
        assert_eq!(clean_video_title("Clip#shorts#fyp"), "Clip");
        assert_eq!(clean_video_title("C# tutorial #shorts"), "C# tutorial");
        assert_eq!(
            video_stem("Goku vs one punch#shorts #goku"),
            "goku_vs_one_punch"
        );
        assert_eq!(clean_video_title("#shorts #ytshorts"), "YouTube video");
        assert_eq!(
            strip_youtube_title_suffix(" Video Name - YouTube "),
            "Video Name"
        );
        assert_eq!(
            fold_title("Video Name - YouTube"),
            fold_title(" video name ")
        );
        assert_eq!(video_stem("Alan’s TV #shorts"), "alan_s_tv");
        assert_eq!(format_duration_seconds(45), "45 sec");
        assert_eq!(format_duration_seconds(900), "15 min");
        assert_eq!(format_duration_seconds(8820), "2 h 27 min");
        assert_eq!(format_timestamp(83), "1:23");
        assert_eq!(format_timestamp(3723), "1:02:03");
    }

    #[test]
    fn youtube_query_keeps_video_id_case() {
        assert_eq!(
            parse_youtube_query("YOUTUBE:CikQoscoTsQ"),
            Some("CikQoscoTsQ".to_string())
        );
        assert_eq!(parse_youtube_query("youtube:short"), None);
    }
}
