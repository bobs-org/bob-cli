//! Shared fake curl for Audible book CLI tests.
//!
//! A fake curl serves the trimmed Audible fixtures by URL shape
//! (catalog API, chapter metadata, product page, cover) and exact URLs
//! for anything else. No test touches the network.
//!
//! The audiobook route (`audiobook_route`) consumes helpers that search
//! tests do not call yet; the allow keeps the gate green.

#![allow(dead_code)]

use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const ASIN: &str = "1250834384";
pub(crate) const CANONICAL: &str = "https://www.audible.com/pd/1250834384";
pub(crate) const TITLE: &str = "Four Thousand Weeks";
pub(crate) const STEM: &str = "four_thousand_weeks";

pub(crate) fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audible")
        .join(name)
}

/// The exact catalog API URL for `ASIN` on `api_host`.
pub(crate) fn catalog_url(api_host: &str, asin: &str) -> String {
    format!(
        "https://{api_host}/1.0/catalog/products/{asin}?response_groups=contributors,media,product_attrs,product_desc,product_extended_attrs,rating,series,category_ladders&image_sizes=500,1024"
    )
}

/// The exact chapter metadata URL for `asin` on `api_host`.
pub(crate) fn content_url(api_host: &str, asin: &str) -> String {
    format!("https://{api_host}/1.0/content/{asin}/metadata?response_groups=chapter_info")
}

/// The surface name the fake curl uses for an exact URL.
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

/// A fake curl serving `$FAKE_CURL_ROOT/<surface>.{status,type,body}` by
/// URL shape (404 when unset) and logging every URL.
pub(crate) struct FakeAudible {
    pub(crate) root: PathBuf,
    pub(crate) curl: PathBuf,
}

impl FakeAudible {
    pub(crate) fn new(temp: &TempDir) -> Self {
        let root = temp.path().join("audible");
        fs::create_dir_all(&root).expect("create fake audible root");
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
  case "$url" in
    *"/1.0/content/"*"/metadata"*) surface=content ;;
    *"/1.0/catalog/products?"*) surface=search ;;
    *"/1.0/catalog/products/"*) surface=catalog ;;
    *"/pd/"*) surface=page ;;
    *) surface=cover ;;
  esac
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
        fake.serve_file(
            "catalog",
            200,
            "application/json",
            &fixture("catalog_four_thousand_weeks.json"),
        );
        fake.serve_file(
            "content",
            200,
            "application/json",
            &fixture("chapters_four_thousand_weeks.json"),
        );
        fake.serve_file(
            "page",
            200,
            "text/html",
            &fixture("product_page_four_thousand_weeks.html"),
        );
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F'];
        jpeg.extend_from_slice(&[0; 24]);
        fake.serve("cover", 200, "image/jpeg", &jpeg);
        fake
    }

    /// Serve `body` for exactly `url`, ahead of every URL shape.
    pub(crate) fn serve_url(
        &self,
        url: &str,
        status: u16,
        content_type: &str,
        body: &[u8],
    ) {
        self.serve(&url_surface(url), status, content_type, body);
    }

    /// Serve `body` for every URL with the shape `surface`.
    pub(crate) fn serve(
        &self,
        surface: &str,
        status: u16,
        content_type: &str,
        body: &[u8],
    ) {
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

    /// Serve the file at `path` for every URL with the shape `surface`.
    pub(crate) fn serve_file(
        &self,
        surface: &str,
        status: u16,
        content_type: &str,
        path: &Path,
    ) {
        self.serve(
            surface,
            status,
            content_type,
            &fs::read(path).expect("read fixture"),
        );
    }

    /// The requested URLs, in order.
    pub(crate) fn requests(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("requests.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}
