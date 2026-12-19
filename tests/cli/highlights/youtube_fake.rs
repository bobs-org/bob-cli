//! Shared fake curl for YouTube video CLI tests.
//!
//! Serves exact URLs from `$FAKE_CURL_ROOT/url-<sanitized>.{status,type,body}`
//! (404 when unset) and logs every URL requested. No test touches the
//! network.

#![allow(dead_code)]

use crate::support::*;
use std::fs;
use std::path::PathBuf;

pub(crate) const SHORT_ID: &str = "CikQoscoTsQ";
pub(crate) const SHORT_CANONICAL: &str =
    "https://www.youtube.com/watch?v=CikQoscoTsQ";
pub(crate) const SHORT_RAW_TITLE: &str =
    "Credits to Gasisa AI #shorts #ytshorts";
pub(crate) const SHORT_CLEAN_TITLE: &str = "Credits to Gasisa AI";
pub(crate) const SHORT_STEM: &str = "credits_to_gasisa_ai";

pub(crate) const LONG_ID: &str = "dQw4w9WgXcQ";
pub(crate) const LONG_CANONICAL: &str =
    "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
pub(crate) const LONG_TITLE: &str = "Rust Async Deep Dive";
pub(crate) const LONG_STEM: &str = "rust_async_deep_dive";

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

pub(crate) fn tiny_jpeg() -> Vec<u8> {
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F'];
    jpeg.extend_from_slice(&[0; 24]);
    jpeg
}

pub(crate) struct FakeYoutube {
    pub(crate) root: PathBuf,
    pub(crate) curl: PathBuf,
}

impl FakeYoutube {
    pub(crate) fn new(temp: &TempDir) -> Self {
        let root = temp.path().join("youtube-curl");
        fs::create_dir_all(&root).expect("create fake youtube root");
        let curl = root.join("fake-curl.sh");
        write_executable(
            &curl,
            r#"#!/bin/sh
ROOT="$FAKE_CURL_ROOT"
dest=""
url=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
  url="$arg"
done
printf '%s\n' "$url" >> "$ROOT/requests.log"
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
if [ -f "$ROOT/$surface.status" ]; then status="$(cat "$ROOT/$surface.status")"; fi
if [ -f "$ROOT/$surface.type" ]; then type="$(cat "$ROOT/$surface.type")"; fi
if [ -f "$ROOT/$surface.body" ]; then cp "$ROOT/$surface.body" "$dest"; else : > "$dest"; fi
printf '%s\n%s\n\n' "$status" "$type"
"#,
        );
        let fake = Self { root, curl };
        fake.seed_short_default();
        fake.seed_longform_default();
        fake
    }

    pub(crate) fn seed_short_default(&self) {
        self.serve_oembed(
            SHORT_ID,
            200,
            &serde_json::json!({
                "title": SHORT_RAW_TITLE,
                "author_name": "Gasisa AI",
                "author_url": "https://www.youtube.com/@gasisa_ai",
                "thumbnail_url": format!("https://i.ytimg.com/vi/{SHORT_ID}/hqdefault.jpg"),
            })
            .to_string(),
        );
        self.serve_shorts(
            SHORT_ID,
            200,
            r#"<html><script>"lengthSeconds":"45"</script></html>"#,
        );
        self.serve_watch(
            SHORT_ID,
            200,
            r#"<html><script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"LOGIN_REQUIRED"}};</script><script>var ytInitialData = {"contents":{},"metadata":{"dateText":{"simpleText":"Dec 17, 2026"}},"channel":{"canonicalBaseUrl":"/@gasisa_ai"},"attributedDescription":{"content":"Short clip description"}};</script></html>"#,
        );
        self.serve_poster(
            &format!("https://i.ytimg.com/vi/{SHORT_ID}/oar2.jpg"),
            200,
            "image/jpeg",
            &tiny_jpeg(),
        );
    }

    pub(crate) fn seed_longform_default(&self) {
        self.serve_oembed(
            LONG_ID,
            200,
            &serde_json::json!({
                "title": LONG_TITLE,
                "author_name": "Rust Systems",
                "author_url": "https://www.youtube.com/@rustsystems",
                "thumbnail_url": format!("https://i.ytimg.com/vi/{LONG_ID}/hqdefault.jpg"),
            })
            .to_string(),
        );
        self.serve_shorts(LONG_ID, 303, "");
        self.serve_watch(
            LONG_ID,
            200,
            r#"<html><script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"LOGIN_REQUIRED"}};</script><script>var ytInitialData = {"metadata":{"dateText":{"simpleText":"Jul 1, 2026"}},"channel":{"canonicalBaseUrl":"/@rustsystems"},"attributedDescription":{"content":"Deep dive 01:23 walkthrough\nSubscribe to my channel"},"markersMap":[{"marker":{"markerKey":"DESCRIPTION_CHAPTERS","value":{"chapters":[{"chapterRenderer":{"title":{"simpleText":"Intro"},"timeRangeStartMillis":0,"startTimeText":{"simpleText":"0:00"}}},{"chapterRenderer":{"title":{"simpleText":"Executors"},"timeRangeStartMillis":83000,"startTimeText":{"simpleText":"1:23"}}},{"chapterRenderer":{"title":{"simpleText":"Pinning"},"timeRangeStartMillis":300000,"startTimeText":{"simpleText":"5:00"}}}]}}}]};</script></html>"#,
        );
        self.serve_poster(
            &format!("https://i.ytimg.com/vi/{LONG_ID}/maxresdefault.jpg"),
            200,
            "image/jpeg",
            &tiny_jpeg(),
        );
    }

    pub(crate) fn serve_url(
        &self,
        url: &str,
        status: u16,
        content_type: &str,
        body: &[u8],
    ) {
        let surface = url_surface(url);
        fs::write(
            self.root.join(format!("{surface}.status")),
            status.to_string(),
        )
        .expect("write fake status");
        fs::write(self.root.join(format!("{surface}.type")), content_type)
            .expect("write fake type");
        fs::write(self.root.join(format!("{surface}.body")), body)
            .expect("write fake body");
    }

    pub(crate) fn serve_oembed(&self, video_id: &str, status: u16, body: &str) {
        self.serve_url(
            &oembed_url(video_id),
            status,
            "application/json",
            body.as_bytes(),
        );
    }

    pub(crate) fn serve_shorts(&self, video_id: &str, status: u16, body: &str) {
        self.serve_url(
            &shorts_url(video_id),
            status,
            "text/html",
            body.as_bytes(),
        );
    }

    pub(crate) fn serve_watch(&self, video_id: &str, status: u16, body: &str) {
        self.serve_url(
            &watch_url(video_id),
            status,
            "text/html",
            body.as_bytes(),
        );
    }

    pub(crate) fn serve_api(
        &self,
        video_id: &str,
        key: &str,
        status: u16,
        body: &str,
    ) {
        self.serve_url(
            &data_api_url(video_id, key),
            status,
            "application/json",
            body.as_bytes(),
        );
    }

    pub(crate) fn serve_poster(
        &self,
        url: &str,
        status: u16,
        content_type: &str,
        body: &[u8],
    ) {
        self.serve_url(url, status, content_type, body);
    }

    pub(crate) fn clear_requests(&self) {
        let _ = fs::remove_file(self.root.join("requests.log"));
    }

    pub(crate) fn requests(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("requests.log"))
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }
}
