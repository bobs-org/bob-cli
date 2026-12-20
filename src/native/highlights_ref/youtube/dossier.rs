//! The video dossier builder: metadata ladder, poster cascade,
//! offline `youtube_video` adapter payload, and quiet PDF.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};

use super::super::clip_adapter::{
    AdapterFailure, ClipAdapterClient, RenderRequest, TablesSettings,
};
use super::super::fetch::fetch_url_capped;
use super::metadata::{fetch_youtube_with_oembed, OembedFloor, YoutubeError};
use super::{VideoFormat, YoutubeChapter, YoutubeMetadata};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VideoOverrides {
    pub(crate) title: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) published: Option<String>,
}

const WORKDIR_NAME: &str = "youtube";
const ASSETS_DIR: &str = "assets";
pub(crate) const PAYLOAD_KIND: &str = "youtube_video";

/// Poster cascade caps.
const POSTER_MAX_TIME_SECS: u64 = 5;
const POSTER_MAX_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct Dossier {
    pub(crate) metadata: YoutubeMetadata,
    pub(crate) poster: Option<PathBuf>,
    pub(crate) description_html: String,
    pub(crate) captured: String,
    pub(crate) warnings: Vec<String>,
    workdir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderedDossier {
    pub(crate) pdf: PathBuf,
    pub(crate) source_html: Option<String>,
    pub(crate) code_anchors: Option<String>,
    pub(crate) warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DossierError {
    Metadata(YoutubeError),
    Render {
        message: String,
        hint: Option<String>,
    },
    Io {
        message: String,
    },
}

impl DossierError {
    pub(crate) fn render(&self) -> String {
        match self {
            Self::Metadata(error) => error.render(),
            Self::Render { message, hint } => hint.as_ref().map_or_else(
                || message.clone(),
                |hint| format!("{message}\nhint: {hint}"),
            ),
            Self::Io { message } => message.clone(),
        }
    }

    fn from_adapter(failure: AdapterFailure) -> Self {
        Self::Render {
            message: failure.message,
            hint: failure.hint,
        }
    }
}

/// Fetch facts, poster, and segmented description into scratch.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn prepare(
    video_id: &str,
    input_form: super::InputForm,
    shared_at_seconds: Option<u32>,
    enrich_auto: bool,
    api_key: Option<&str>,
    captured: &str,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Result<Dossier, DossierError> {
    prepare_with_overrides_and_oembed(
        video_id,
        input_form,
        shared_at_seconds,
        enrich_auto,
        api_key,
        &VideoOverrides::default(),
        captured,
        scratch,
        progress,
        None,
    )
}

/// Fetch facts, poster, and segmented description into scratch, applying
/// explicit CLI overrides (`-T`, `-A`, `-p`) and reusing a pre-fetched
/// `oEmbed` floor when supplied.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_with_overrides_and_oembed(
    video_id: &str,
    input_form: super::InputForm,
    shared_at_seconds: Option<u32>,
    enrich_auto: bool,
    api_key: Option<&str>,
    overrides: &VideoOverrides,
    captured: &str,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
    prefetched_oembed: Option<&OembedFloor>,
) -> Result<Dossier, DossierError> {
    let workdir = scratch.join(WORKDIR_NAME);
    fs::create_dir_all(&workdir).map_err(|error| DossierError::Io {
        message: format!("create {}: {error}", workdir.display()),
    })?;
    let (mut metadata, mut warnings) = fetch_youtube_with_oembed(
        video_id,
        input_form,
        enrich_auto,
        api_key,
        shared_at_seconds,
        &workdir,
        progress,
        prefetched_oembed,
    )
    .map_err(DossierError::Metadata)?;
    // Timestamp-line fallback when structured markers are absent.
    if metadata.chapters.is_empty() && !metadata.description.is_empty() {
        let fallback = super::chapters::chapters_from_description(
            &metadata.description,
            metadata.duration_seconds,
        );
        if !fallback.is_empty() {
            metadata.chapters = fallback;
            metadata.chapters_source = "timestamp_lines".to_string();
        }
    }
    if let Some(title) = overrides
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
    {
        metadata.title = title.to_string();
    }
    if let Some(author) = overrides
        .author
        .as_deref()
        .map(str::trim)
        .filter(|author| !author.is_empty())
    {
        metadata.channel = Some(author.to_string());
    }
    if let Some(published) = overrides
        .published
        .as_deref()
        .map(str::trim)
        .filter(|published| !published.is_empty())
    {
        metadata.published = Some(published.to_string());
    }
    let assets = workdir.join(ASSETS_DIR);
    let (poster, poster_warning) = fetch_poster(&metadata, &assets, progress);
    if let Some(warning) = poster_warning {
        warnings.push(warning);
    }
    let description_html =
        segment_description(&metadata.description, &metadata.video_id);
    Ok(Dossier {
        metadata,
        poster,
        description_html,
        captured: captured.to_string(),
        warnings,
        workdir,
    })
}

/// Poster frame cascade, saved offline as `assets/thumb.jpg`.
/// Shorts: `oar2.jpg` first; standard: `maxresdefault.jpg` first.
fn fetch_poster(
    metadata: &YoutubeMetadata,
    assets_dir: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> (Option<PathBuf>, Option<String>) {
    let id = &metadata.video_id;
    let mut candidates = match metadata.video_format {
        VideoFormat::Short => vec![
            format!("https://i.ytimg.com/vi/{id}/oar2.jpg"),
            format!("https://i.ytimg.com/vi/{id}/sddefault.jpg"),
            format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
        ],
        VideoFormat::Standard => vec![
            format!("https://i.ytimg.com/vi/{id}/maxresdefault.jpg"),
            format!("https://i.ytimg.com/vi/{id}/sddefault.jpg"),
            format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
        ],
    };
    if let Some(thumb) = &metadata.thumbnail_url {
        candidates.push(thumb.clone());
    }
    if let Err(error) = fs::create_dir_all(assets_dir) {
        return (
            None,
            Some(format!(
                "poster art missing: create {}: {error}",
                assets_dir.display()
            )),
        );
    }
    for url in candidates {
        let download = assets_dir.join("thumb.download");
        let fetched = match fetch_url_capped(
            &url,
            &download,
            POSTER_MAX_TIME_SECS,
            POSTER_MAX_BYTES,
            progress,
        ) {
            Ok(fetched) => fetched,
            Err(_) => {
                fs::remove_file(&download).ok();
                continue;
            }
        };
        if fetched.status != 200 {
            fs::remove_file(&download).ok();
            continue;
        }
        let body = fs::read(&download).unwrap_or_default();
        if !is_image(&body) {
            fs::remove_file(&download).ok();
            continue;
        }
        let path = assets_dir.join("thumb.jpg");
        if fs::rename(&download, &path).is_ok() {
            return (Some(path), None);
        }
        fs::remove_file(&download).ok();
    }
    (
        None,
        Some(
            "poster art missing: YouTube thumbnails were unavailable; using a typographic play plate"
                .to_string(),
        ),
    )
}

fn is_image(body: &[u8]) -> bool {
    body.starts_with(&[0xFF, 0xD8, 0xFF])
        || body.starts_with(b"\x89PNG\r\n\x1a\n")
        || (body.len() >= 12
            && &body[..4] == b"RIFF"
            && &body[8..12] == b"WEBP")
}

/// Quiet promo/social tails and linkify `MM:SS` / `H:MM:SS`
/// timestamps to `watch?v=<ID>&t=<secs>s`.
pub(crate) fn segment_description(description: &str, video_id: &str) -> String {
    let mut paragraphs: Vec<String> = description
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    // Quiet trailing promo tails.
    while paragraphs.last().is_some_and(|line| is_promo_tail(line)) {
        paragraphs.pop();
    }
    paragraphs
        .into_iter()
        .map(|line| format!("<p>{}</p>", linkify_timestamps(&line, video_id)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_promo_tail(line: &str) -> bool {
    let folded = line.to_ascii_lowercase();
    [
        "subscribe",
        "follow me",
        "patreon",
        "sponsor",
        "affiliate",
        "discount code",
        "use code ",
        "instagram",
        "twitter",
        "tiktok",
        "discord",
        "facebook.com",
        "merch",
        "giveaway",
        "link in bio",
        "chapters:",
    ]
    .iter()
    .any(|pattern| folded.contains(pattern))
}

fn linkify_timestamps(line: &str, video_id: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"(?P<stamp>[0-9]{1,2}:[0-9]{2}(?::[0-9]{2})?)")
            .expect("valid timestamp regex")
    });
    // Escape first, then linkify (timestamps contain no HTML).
    let escaped = html_escape(line);
    re.replace_all(&escaped, |caps: &regex::Captures| {
        let stamp = &caps["stamp"];
        match super::chapters::parse_timestamp(stamp) {
            Some(secs) => format!(
                "<a href=\"https://www.youtube.com/watch?v={video_id}&amp;t={secs}s\">{stamp}</a>"
            ),
            None => stamp.to_string(),
        }
    })
    .into_owned()
}

fn html_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Dossier {
    pub(crate) fn canonical_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.metadata.video_id)
    }

    pub(crate) fn stem(&self) -> String {
        super::video_stem(&self.metadata.title)
    }

    pub(crate) fn pdf_author(&self) -> Option<String> {
        self.metadata.channel.clone()
    }

    pub(crate) fn duration_display(&self) -> Option<String> {
        self.metadata
            .duration_seconds
            .map(super::format_duration_seconds)
    }

    pub(crate) fn chapter_count(&self) -> usize {
        self.metadata.chapters.len()
    }

    pub(crate) fn has_poster(&self) -> bool {
        self.poster.is_some()
    }

    pub(crate) fn capture_summary(&self) -> String {
        match self.metadata.video_format {
            VideoFormat::Short => "video dossier · Short".to_string(),
            VideoFormat::Standard => {
                let count = self.metadata.chapters.len();
                match count {
                    0 => "video dossier · no chapters".to_string(),
                    1 => "video dossier · 1 chapter".to_string(),
                    count => format!("video dossier · {count} chapters"),
                }
            }
        }
    }

    pub(crate) fn video_snapshot(&self) -> Vec<u8> {
        let chapters: Vec<Value> = self
            .metadata
            .chapters
            .iter()
            .map(|chapter: &YoutubeChapter| {
                json!({
                    "start_secs": chapter.start_secs,
                    "title": chapter.title,
                })
            })
            .collect();
        serde_json::to_vec_pretty(&json!({
            "fetched_at": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            "video_id": self.metadata.video_id,
            "original_title": self.metadata.original_title,
            "channel_url": self.metadata.channel_url,
            "channel_handle": self.metadata.channel_handle,
            "video_format": self.metadata.video_format.as_str(),
            "duration_seconds": self.metadata.duration_seconds,
            "shared_at_seconds": self.metadata.shared_at_seconds,
            "chapters": chapters,
            "chapters_source": self.metadata.chapters_source,
            "metadata_tier": self.metadata.metadata_tier,
        }))
        .unwrap_or_default()
    }

    pub(crate) fn article_json(&self) -> Value {
        let poster = self
            .poster
            .as_ref()
            .and_then(|path| path.file_name().and_then(|name| name.to_str()))
            .map(|name| format!("{ASSETS_DIR}/{name}"));
        let chapters: Vec<Value> = self
            .metadata
            .chapters
            .iter()
            .map(|chapter: &YoutubeChapter| {
                json!({
                    "start_secs": chapter.start_secs,
                    "title": chapter.title,
                })
            })
            .collect();
        json!({
            "kind": PAYLOAD_KIND,
            "title": self.metadata.title,
            "source_url": self.canonical_url(),
            "captured": self.captured,
            "published": self.metadata.published,
            "language": null,
            "youtube_video": {
                "video_id": self.metadata.video_id,
                "channel": self.metadata.channel,
                "channel_url": self.metadata.channel_url,
                "channel_handle": self.metadata.channel_handle,
                "video_format": self.metadata.video_format.as_str(),
                "duration_seconds": self.metadata.duration_seconds,
                "shared_at_seconds": self.metadata.shared_at_seconds,
                "poster": poster,
                "access_url": self.canonical_url(),
                "description_html": self.description_html,
                "chapters": chapters,
                "chapters_source": self.metadata.chapters_source,
                "metadata_tier": self.metadata.metadata_tier,
                "provenance": [
                    {"label": "Metadata", "source": self.metadata.metadata_tier.clone()},
                ],
            }
        })
    }

    pub(in crate::native::highlights_ref) fn render(
        &self,
        tables: TablesSettings,
    ) -> Result<RenderedDossier, DossierError> {
        let io =
            |what: &str, path: &Path, error: std::io::Error| DossierError::Io {
                message: format!("{what} {}: {error}", path.display()),
            };
        let workdir = std::path::absolute(&self.workdir)
            .map_err(|error| io("resolve", &self.workdir, error))?;
        let article_json = workdir.join("article.json");
        let payload = serde_json::to_vec_pretty(&self.article_json()).map_err(
            |error| DossierError::Io {
                message: format!("encode the video payload: {error}"),
            },
        )?;
        fs::write(&article_json, payload)
            .map_err(|error| io("write", &article_json, error))?;
        let out_pdf = workdir.join("youtube.pdf");
        let request = RenderRequest::new(
            article_json.to_string_lossy().into_owned(),
            workdir.to_string_lossy().into_owned(),
            out_pdf.to_string_lossy().into_owned(),
            tables,
        );
        let client =
            ClipAdapterClient::resolve().map_err(DossierError::from_adapter)?;
        let response = client
            .render(&request)
            .map_err(DossierError::from_adapter)?;
        if !out_pdf.is_file() {
            return Err(DossierError::Render {
                message: format!(
                    "render: the web clip adapter wrote no PDF at {}",
                    out_pdf.display()
                ),
                hint: None,
            });
        }
        Ok(RenderedDossier {
            pdf: out_pdf,
            source_html: response.source_html,
            code_anchors: response.code_anchors,
            warnings: response.warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{test_support::FakeYoutube, InputForm};
    use super::*;

    const ID: &str = "CikQoscoTsQ";

    #[test]
    fn article_json_links_poster_and_chapters() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(
            ID,
            200,
            r#"{"title":"Goku #shorts","author_name":"DB"}"#,
        );
        fake.serve_shorts(ID, 303, "");
        let dossier = prepare(
            ID,
            InputForm::Watch,
            Some(83),
            true,
            None,
            "2026-12-19",
            &fake.scratch("dossier"),
            None,
        )
        .expect("dossier");
        let payload = dossier.article_json();
        assert_eq!(payload["kind"], "youtube_video");
        assert_eq!(payload["title"], "Goku");
        assert_eq!(
            payload["source_url"],
            "https://www.youtube.com/watch?v=CikQoscoTsQ"
        );
        assert_eq!(payload["youtube_video"]["shared_at_seconds"], json!(83));
        let snapshot: Value = serde_json::from_slice(&dossier.video_snapshot())
            .expect("video.json");
        assert_eq!(snapshot["video_id"], ID);
        assert_eq!(snapshot["original_title"], "Goku #shorts");
    }

    #[test]
    fn poster_falls_back_to_typographic_plate_when_thumbnails_miss() {
        let fake = FakeYoutube::new();
        fake.serve_oembed(ID, 200, r#"{"title":"Goku"}"#);
        fake.serve_shorts(ID, 303, "");
        // No poster fixtures: every thumbnail 404s.
        let dossier = prepare(
            ID,
            InputForm::Watch,
            None,
            true,
            None,
            "2026-12-19",
            &fake.scratch("poster-fallback"),
            None,
        )
        .expect("dossier");
        assert_eq!(dossier.poster, None);
        assert!(
            dossier
                .warnings
                .iter()
                .any(|warning| warning.contains("poster art missing")),
            "{:?}",
            dossier.warnings
        );
        let payload = dossier.article_json();
        assert_eq!(payload["youtube_video"]["poster"], Value::Null);
    }

    #[test]
    fn description_quietens_promo_and_links_timestamps() {
        let html = segment_description(
            "Hello 01:23 world\nSubscribe to my channel\n",
            ID,
        );
        assert!(html.contains("watch?v=CikQoscoTsQ&amp;t=83s"), "{html}");
        assert!(!html.contains("Subscribe"), "{html}");
    }
}
