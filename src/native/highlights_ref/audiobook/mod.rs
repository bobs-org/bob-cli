//! Audible book metadata: a browserless catalog ladder
//! ([`metadata`]), first-party chapter metadata ([`chapters`]), and cover
//! art through `podcast::cover::fetch_cover`.
//!
//! The ladder fetches the public catalog API first and falls back to the
//! product page's Schema.org `Audiobook` JSON-LD, failing closed when
//! neither yields a real single-book title. Series and podcast products
//! refuse with teaching hints and write nothing. Chapters fail open
//! behind `highlights.audible.chapters`: any failure is exactly one
//! warning and a chapterless dossier.
//!
//! Nothing here prints. Each degradation becomes exactly one warning
//! string, the way `podcast::dossier` does it.

pub(crate) mod chapters;
pub(crate) mod dossier;
pub(crate) mod metadata;

use std::path::Path;

use super::audible;
use super::podcast::cover::{fetch_cover, CoverOutcome};

/// Size cap for the catalog and chapter JSON bodies.
pub(crate) const JSON_MAX_BYTES: u64 = 1024 * 1024;

/// Size cap for the product page HTML.
pub(crate) const PAGE_MAX_BYTES: u64 = 5 * 1024 * 1024;

/// Per-request time cap for every ladder fetch.
pub(crate) const FETCH_MAX_TIME_SECS: u64 = 30;

/// The public catalog API URL for one book.
pub(crate) fn catalog_url(api_host: &str, asin: &str) -> String {
    format!(
        "https://{api_host}/1.0/catalog/products/{asin}?response_groups=contributors,media,product_attrs,product_desc,product_extended_attrs,rating,series,category_ladders&image_sizes=500,1024"
    )
}

/// The first-party chapter metadata URL for one book.
pub(crate) fn content_url(api_host: &str, asin: &str) -> String {
    format!(
        "https://{api_host}/1.0/content/{asin}/metadata?response_groups=chapter_info"
    )
}

/// The store product page URL for one book.
pub(crate) fn product_url(store_host: &str, asin: &str) -> String {
    format!("https://www.{store_host}/pd/{asin}")
}

/// The store and API hosts for a marketplace code, or `None` for an
/// unknown code.
pub(crate) fn hosts_for_code(code: &str) -> Option<(&'static str, String)> {
    let store = audible::store_host_for_code(code)?;
    let api = audible::api_host_for_code(code)?;
    Some((store, api))
}

/// Format `names` the way author and narrator bylines print: `A`,
/// `A and B`, or `A, B, and C`. `None` when there are no names.
pub(crate) fn format_names(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [only] => Some(only.clone()),
        [first, second] => Some(format!("{first} and {second}")),
        _ => {
            let (last, rest) = names.split_last().expect("non-empty");
            Some(format!("{}, and {last}", rest.join(", ")))
        }
    }
}

/// Format whole minutes the way the dossier and frontmatter print them:
/// `45 min`, `6 h 13 min`, or `2 h` on an exact hour.
pub(crate) fn format_duration_minutes(minutes: u64) -> String {
    let hours = minutes / 60;
    let rest = minutes % 60;
    if hours == 0 {
        format!("{rest} min")
    } else if rest == 0 {
        format!("{hours} h")
    } else {
        format!("{hours} h {rest} min")
    }
}

/// Parse an ISO-8601 duration (`PT6H13M`) into whole minutes, rounding
/// half a minute up. `None` for anything else.
pub(crate) fn parse_iso8601_minutes(raw: &str) -> Option<u64> {
    let rest = raw.strip_prefix("PT")?;
    if rest.is_empty() {
        return None;
    }
    let mut seconds: f64 = 0.0;
    let mut cursor = rest;
    let mut seen = false;
    for designator in ['H', 'M', 'S'] {
        if let Some(index) = cursor.find(designator) {
            let (number, after) = cursor.split_at(index);
            let value: f64 = number.parse().ok()?;
            seconds += value
                * match designator {
                    'H' => 3600.0,
                    'M' => 60.0,
                    _ => 1.0,
                };
            seen = true;
            cursor = &after[1..];
        }
    }
    if !seen || !cursor.is_empty() {
        return None;
    }
    Some(((seconds + 30.0) / 60.0).floor() as u64)
}

/// Map a catalog language name to its two-letter code (`english`
/// becomes `en`); two-letter codes pass through lowercased. `None`
/// when the name is unknown, so the dossier prints no language rather
/// than an invented one.
pub(crate) fn map_language(raw: &str) -> Option<String> {
    let folded = raw.trim().to_ascii_lowercase();
    match folded.as_str() {
        "english" => Some("en".to_string()),
        "french" => Some("fr".to_string()),
        "german" => Some("de".to_string()),
        "spanish" => Some("es".to_string()),
        "italian" => Some("it".to_string()),
        "japanese" => Some("ja".to_string()),
        "portuguese" => Some("pt".to_string()),
        _ if folded.len() == 2
            && folded.bytes().all(|byte| byte.is_ascii_alphabetic()) =>
        {
            Some(folded)
        }
        _ => None,
    }
}

/// Download the cover the ladder chose into `dest_dir` as
/// `cover.<ext>`, reusing the podcast cover fetcher. A missing cover is
/// one warning; a dossier without art is still a dossier.
pub(crate) fn fetch_audiobook_cover(
    url: Option<&str>,
    dest_dir: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> CoverOutcome {
    let Some(url) = url else {
        return CoverOutcome::Missing {
            warning:
                "cover art missing: Audible's catalog metadata names no image"
                    .to_string(),
        };
    };
    match fetch_cover(Some(url), dest_dir, progress) {
        CoverOutcome::Fetched(cover) => CoverOutcome::Fetched(cover),
        CoverOutcome::Missing { warning } => CoverOutcome::Missing {
            warning: warning.replace(
                "Spotify's episode metadata",
                "Audible's catalog metadata",
            ),
        },
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A fake `curl` serving canned Audible responses by exact URL. No
    //! test touches the network.

    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use crate::native::env::TestEnvGuard;

    /// One canned surface: `catalog`, `content`, `page`, or `cover`
    /// (any other URL), unless [`Self::serve_url`] claimed the exact
    /// URL.
    pub(crate) struct FakeAudible {
        pub(crate) root: tempfile::TempDir,
        _guard: TestEnvGuard,
    }

    impl FakeAudible {
        /// A fake curl whose every surface answers 404 until
        /// [`Self::serve`] sets it.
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

        /// Serve `body` with `status` and `content_type` for `surface`.
        pub(crate) fn serve(
            &self,
            surface: &str,
            status: u16,
            content_type: &str,
            body: &[u8],
        ) {
            let root = self.root.path();
            fs::write(
                root.join(format!("{surface}.status")),
                status.to_string(),
            )
            .expect("write fake status");
            fs::write(root.join(format!("{surface}.type")), content_type)
                .expect("write fake content type");
            fs::write(root.join(format!("{surface}.body")), body)
                .expect("write fake body");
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

        /// Serve a fixture file for exactly `url`.
        pub(crate) fn serve_fixture(
            &self,
            url: &str,
            status: u16,
            content_type: &str,
            fixture: &Path,
        ) {
            let body = fs::read(fixture).expect("read audible fixture");
            self.serve_url(url, status, content_type, &body);
        }

        /// Make `surface` fail the way curl exits with `code`.
        pub(crate) fn fail(&self, surface: &str, code: i32) {
            fs::write(
                self.root.path().join(format!("{surface}.exit")),
                code.to_string(),
            )
            .expect("write fake exit");
        }

        /// Fail exactly `url` the way curl exits with `code`.
        pub(crate) fn fail_url(&self, url: &str, code: i32) {
            self.fail(&url_surface(url), code);
        }

        /// The requested URLs, in order.
        pub(crate) fn requests(&self) -> Vec<String> {
            fs::read_to_string(self.root.path().join("requests.log"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        /// A fresh scratch directory under the fake root.
        pub(crate) fn scratch(&self, name: &str) -> PathBuf {
            let dir = self.root.path().join("scratch").join(name);
            fs::create_dir_all(&dir).expect("create scratch");
            dir
        }

        /// The trimmed live fixtures, by file name.
        pub(crate) fn fixture(name: &str) -> PathBuf {
            fixture(name)
        }
    }

    /// The surface name the fake curl uses for an exact URL: `url-`
    /// plus every byte that is not ASCII alphanumeric turned into `_`
    /// (the script's `tr -c 'A-Za-z0-9' '_'`).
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
# Fake curl for Audible tests: picks the exact-URL surface when one is
# set, else a surface by URL shape, logs the URL, and serves
# $ROOT/<surface>.{status,type,body} (404 when unset).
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
"#;
        crate::native::test_stub::write_executable_stub(&path, script);
        path
    }

    /// The trimmed live fixtures, by file name.
    pub(crate) fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audible")
            .join(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_format_like_byline() {
        assert_eq!(format_names(&[]), None);
        assert_eq!(
            format_names(&["Oliver Burkeman".to_string()]),
            Some("Oliver Burkeman".to_string())
        );
        assert_eq!(
            format_names(&["A".to_string(), "B".to_string()]),
            Some("A and B".to_string())
        );
        assert_eq!(
            format_names(&["A".to_string(), "B".to_string(), "C".to_string()]),
            Some("A, B, and C".to_string())
        );
    }

    #[test]
    fn durations_print_like_the_dossier() {
        assert_eq!(format_duration_minutes(45), "45 min");
        assert_eq!(format_duration_minutes(373), "6 h 13 min");
        assert_eq!(format_duration_minutes(120), "2 h");
    }

    #[test]
    fn iso8601_durations_become_minutes() {
        assert_eq!(parse_iso8601_minutes("PT6H13M"), Some(373));
        assert_eq!(parse_iso8601_minutes("PT45M"), Some(45));
        assert_eq!(parse_iso8601_minutes("PT1H"), Some(60));
        assert_eq!(parse_iso8601_minutes("PT30S"), Some(1));
        assert_eq!(parse_iso8601_minutes("PT6H13M22S"), Some(373));
        for bad in ["", "PT", "6H13M", "PT6H13", "P1DT2H", "PT1H2M3"] {
            assert_eq!(parse_iso8601_minutes(bad), None, "{bad}");
        }
    }

    #[test]
    fn languages_map_to_codes() {
        assert_eq!(map_language("english"), Some("en".to_string()));
        assert_eq!(map_language("EN"), Some("en".to_string()));
        assert_eq!(map_language("de"), Some("de".to_string()));
        assert_eq!(map_language("Klingon"), None);
    }

    #[test]
    fn marketplace_hosts_come_from_audible() {
        let (store, api) = hosts_for_code("us").expect("us resolves");
        assert_eq!(store, "audible.com");
        assert_eq!(api, "api.audible.com");
        assert_eq!(catalog_url(&api, "1250834384"), "https://api.audible.com/1.0/catalog/products/1250834384?response_groups=contributors,media,product_attrs,product_desc,product_extended_attrs,rating,series,category_ladders&image_sizes=500,1024");
        assert_eq!(
            product_url(store, "1250834384"),
            "https://www.audible.com/pd/1250834384"
        );
        assert!(hosts_for_code("xx").is_none());
    }

    #[test]
    fn missing_cover_is_one_audible_warning() {
        use tempfile::tempdir;
        let dir = tempdir().expect("scratch");
        match fetch_audiobook_cover(None, dir.path(), None) {
            CoverOutcome::Missing { warning } => {
                assert!(warning.contains("Audible"), "{warning}");
                assert_eq!(warning.matches("cover art missing").count(), 1);
            }
            CoverOutcome::Fetched(_) => panic!("no cover expected"),
        }
    }
}
