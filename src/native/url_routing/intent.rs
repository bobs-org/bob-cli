//! URL-intent classifier, display formatting, and URL-list detection.
//!
//! `classify_token` is pure and makes no I/O calls. It accepts only a
//! strict bare URL: no whitespace, an optional single `<…>` wrapper, an
//! `http`/`https` scheme, a successful `validate_and_clean`, and a host
//! that is not an IP literal and contains at least one `.` with
//! non-empty labels.

use crate::native::highlights_ref::{
    audible::AudibleLink, spotify::SpotifyLink, validate_and_clean,
    youtube::YouTubeLink, ArxivPaper,
};

/// How the URL would likely be clipped. Only a hint; the real route is
/// chosen at fetch time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteHint {
    Arxiv,
    Pdf,
    Article,
    /// A Spotify episode link, or a Spotify short link the worker
    /// resolves.
    Podcast,
    /// An Audible book link.
    Audiobook,
    /// A single YouTube video link.
    Video,
}

impl RouteHint {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RouteHint::Arxiv => "arxiv",
            RouteHint::Pdf => "pdf",
            RouteHint::Article => "article",
            RouteHint::Podcast => "podcast",
            RouteHint::Audiobook => "audiobook",
            RouteHint::Video => "video",
        }
    }
}

/// A classified bare URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UrlIntent {
    /// As typed, minus any `<>` wrapper.
    pub(crate) original: String,
    /// The cleaned URL (`validate_and_clean` output).
    pub(crate) cleaned: String,
    /// Exactly create's dedupe key.
    pub(crate) dedupe_key: String,
    /// Lowercase host without a leading `www.`.
    pub(crate) host: String,
    /// Normalized host from the user's URL before canonicalization.
    pub(crate) source_host: String,
    /// Scheme-stripped display form.
    pub(crate) display: String,
    /// Clip-route hint.
    pub(crate) route_hint: RouteHint,
    /// A parser warning that should be shown while preserving the URL route.
    pub(crate) warning: Option<String>,
}

/// Classify one token as URL intent. Returns `None` unless every
/// condition in the plan's URL-intent section holds.
pub(crate) fn classify_token(token: &str) -> Option<UrlIntent> {
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return None;
    }
    let original = strip_single_brackets(token)?;
    if original.is_empty() || original.chars().any(char::is_whitespace) {
        return None;
    }
    // Gmail fragments carry identity; never clean or enqueue them as references.
    if crate::native::gmail::ids::parse_gmail_url(&original).is_some() {
        return None;
    }
    let cleaned = validate_and_clean(&original).ok()?;
    let parsed = url::Url::parse(&cleaned.cleaned).ok()?;
    let scheme = parsed.scheme().to_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host_raw = parsed.host_str()?;
    if host_raw.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let labels: Vec<&str> = host_raw.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|label| label.is_empty()) {
        return None;
    }
    let is_arxiv = ArxivPaper::parse(&cleaned.cleaned).is_some();
    let dedupe_key = cleaned.dedupe_key.clone();
    let youtube = if crate::native::highlights_ref::youtube::is_youtube_host(
        &cleaned.source_host,
    ) {
        YouTubeLink::parse(&original)
    } else {
        None
    };
    let route_hint = if is_arxiv {
        RouteHint::Arxiv
    } else if youtube.as_ref().is_some_and(|link| link.video().is_some()) {
        RouteHint::Video
    } else if SpotifyLink::parse(&cleaned.cleaned)
        .is_some_and(|link| link.is_routable())
    {
        RouteHint::Podcast
    } else if AudibleLink::parse(&cleaned.cleaned)
        .is_some_and(|link| link.is_routable())
    {
        RouteHint::Audiobook
    } else if parsed.path().to_lowercase().ends_with(".pdf") {
        RouteHint::Pdf
    } else {
        RouteHint::Article
    };
    let warning = youtube
        .as_ref()
        .and_then(YouTubeLink::video)
        .and_then(|video| video.warning.clone());
    Some(UrlIntent {
        original,
        display: display_url(&cleaned.cleaned),
        dedupe_key,
        host: cleaned.host,
        source_host: cleaned.source_host,
        cleaned: cleaned.cleaned,
        route_hint,
        warning,
    })
}

/// Strip one optional `<…>` wrapper. Returns `None` when the shape is
/// not a single wrapper around a non-empty inner token.
fn strip_single_brackets(token: &str) -> Option<String> {
    if token.starts_with('<') && token.ends_with('>') && token.len() >= 2 {
        Some(token[1..token.len() - 1].to_string())
    } else if token.contains('<') || token.contains('>') {
        None
    } else {
        Some(token.to_string())
    }
}

/// Display form: cleaned URL without its scheme and without a leading
/// `www.`; no trailing `/`; the query is kept. Longer than 60
/// characters is elided in the middle with `…`.
pub(crate) fn display_url(cleaned: &str) -> String {
    let parsed = match url::Url::parse(cleaned) {
        Ok(parsed) => parsed,
        Err(_) => return cleaned.to_string(),
    };
    let mut host = parsed.host_str().unwrap_or_default().to_lowercase();
    if let Some(stripped) = host.strip_prefix("www.") {
        host = stripped.to_string();
    }
    let mut text = host;
    // `port()` already returns `None` for a scheme-default port, so
    // keeping it preserves explicit non-default ports while a spelled-out
    // default still normalizes away (bob-cli-c3).
    if let Some(port) = parsed.port() {
        text.push_str(&format!(":{port}"));
    }
    let path = parsed.path();
    if path != "/" && !path.is_empty() {
        text.push_str(path.trim_end_matches('/'));
    }
    if let Some(query) = parsed.query() {
        text.push('?');
        text.push_str(query);
    }
    if text.chars().count() <= 60 {
        return text;
    }
    let chars: Vec<char> = text.chars().collect();
    let head: String = chars[..30].iter().collect();
    let tail: String = chars[chars.len() - 29..].iter().collect();
    format!("{head}…{tail}")
}

/// Reference intent: the classified URL plus whether companion audio was
/// requested with the `%l` directive. The URL identity
/// (`original`/`cleaned`/`dedupe_key`/display/network target) never
/// includes the directive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefIntent {
    pub(crate) intent: UrlIntent,
    pub(crate) listen: bool,
}

impl RefIntent {
    pub(crate) fn without_listen(intent: UrlIntent) -> Self {
        Self {
            intent,
            listen: false,
        }
    }

    pub(crate) fn with_listen(intent: UrlIntent) -> Self {
        Self {
            intent,
            listen: true,
        }
    }
}

impl std::ops::Deref for RefIntent {
    type Target = UrlIntent;

    fn deref(&self) -> &Self::Target {
        &self.intent
    }
}

impl std::ops::DerefMut for RefIntent {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.intent
    }
}

/// Lexical URL-list line test: a single bare URL, or a bare URL plus
/// the `%l` listen directive, optionally `<…>`-wrapped, with an
/// `http`/`https` scheme that parses with `url::Url::parse`. No policy,
/// validation, or config.
pub(crate) fn is_url_list_line(line: &str) -> bool {
    if line.is_empty() {
        return false;
    }
    // Column zero: no leading whitespace.
    if line.starts_with(char::is_whitespace) {
        return false;
    }
    let tokens: Vec<&str> = line.split_whitespace().collect();
    match tokens.as_slice() {
        [single] => is_url_list_token(single),
        // `URL %l`: a bare URL plus the listen directive.
        [url, marker] if *marker == "%l" => is_url_list_token(url),
        _ => false,
    }
}

fn is_url_list_token(token: &str) -> bool {
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return false;
    }
    let inner = match strip_single_brackets(token) {
        Some(inner) => inner,
        None => return false,
    };
    if inner.is_empty() || inner.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = inner.to_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    url::Url::parse(&inner).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifier_table() {
        // Accepted bare URLs.
        let intent =
            classify_token("https://example.com/post").expect("classify");
        assert_eq!(intent.original, "https://example.com/post");
        assert_eq!(intent.display, "example.com/post");
        assert_eq!(intent.route_hint, RouteHint::Article);

        // Uppercase scheme and host classify; the host normalizes.
        let upper = classify_token("HTTPS://Example.com/Post")
            .expect("uppercase classifies");
        assert_eq!(upper.host, "example.com");

        // Single <> wrapper is stripped.
        let wrapped =
            classify_token("<https://x.org/a>").expect("wrapped classifies");
        assert_eq!(wrapped.original, "https://x.org/a");

        // Query punctuation and tracking parameters survive
        // classification; cleaning strips the fragment.
        let query = classify_token("https://example.com/a?a=1&b=2#frag")
            .expect("query classifies");
        assert!(query.cleaned.contains("?a=1&b=2"));
        assert!(!query.cleaned.contains("#frag"));

        // arXiv and PDF hints.
        let arxiv = classify_token("https://arxiv.org/abs/2602.16844v2")
            .expect("arxiv classifies");
        assert_eq!(arxiv.route_hint, RouteHint::Arxiv);
        assert_eq!(arxiv.dedupe_key, "https://arxiv.org/abs/2602.16844");
        let pdf = classify_token("https://example.com/paper.PDF")
            .expect("pdf classifies");
        assert_eq!(pdf.route_hint, RouteHint::Pdf);

        // Spotify episodes and short links hint `podcast` with the
        // canonical identity; other Spotify links keep `article`.
        let episode = classify_token(
            "https://open.spotify.com/intl-de/episode/4UgVFWty2I8hGAgSvT7pjC?si=x&t=12",
        )
        .expect("episode classifies");
        assert_eq!(episode.route_hint, RouteHint::Podcast);
        assert_eq!(episode.route_hint.as_str(), "podcast");
        assert_eq!(
            episode.cleaned,
            "https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC"
        );
        assert_eq!(episode.dedupe_key, episode.cleaned);
        assert_eq!(
            episode.display,
            "open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC"
        );
        let short = classify_token("https://spotify.link/AbCdEf123")
            .expect("short link classifies");
        assert_eq!(short.route_hint, RouteHint::Podcast);
        let show = classify_token(
            "https://open.spotify.com/show/4UgVFWty2I8hGAgSvT7pjC",
        )
        .expect("show classifies");
        assert_eq!(show.route_hint, RouteHint::Article);

        // Audible books hint `audiobook` with the canonical identity;
        // non-book Audible paths and Amazon product pages keep `article`.
        let book = classify_token(
            "https://m.audible.com/pd/Four-Thousand-Weeks/1250834384?source_code=x#frag",
        )
        .expect("book classifies");
        assert_eq!(book.route_hint, RouteHint::Audiobook);
        assert_eq!(book.route_hint.as_str(), "audiobook");
        assert_eq!(book.cleaned, "https://www.audible.com/pd/1250834384");
        assert_eq!(book.dedupe_key, book.cleaned);
        assert_eq!(book.host, "audible.com");
        for raw in [
            "https://www.audible.com/author/Oliver-Burkeman/B0012345678",
            "https://www.audible.com/search?keywords=x",
            "https://www.amazon.com/dp/B08XZY5ZF7",
        ] {
            let intent = classify_token(raw).expect("classifies");
            assert_eq!(intent.route_hint, RouteHint::Article, "{raw}");
        }

        // Rejected: corporate short links, localhost, IP literals.
        for raw in [
            "http://go/x",
            "http://localhost:8080/a",
            "http://10.0.0.1/a",
            "http://[::1]/a",
            "http://[::ffff:10.0.0.1]/a",
            "https://a.b/c d",
            "ftp://example.com/a",
            "",
            "example.com",
            "https://user@example.com/a",
        ] {
            assert!(classify_token(raw).is_none(), "expected rejection: {raw}");
        }
        // No guessed trailing punctuation is removed: the dot stays.
        let dotted = classify_token("https://example.com/trailing.")
            .expect("trailing dot classifies");
        assert!(dotted.cleaned.contains("trailing."));

        // A trailing dot leaves an empty host label and is rejected.
        assert!(classify_token("https://example.com.").is_none());
    }

    #[test]
    fn display_keeps_explicit_non_default_ports() {
        // A non-default port stays in the display text (bob-cli-c3).
        assert_eq!(
            display_url("https://example.com:8443/a"),
            "example.com:8443/a"
        );
        // A spelled-out default port normalizes away.
        assert_eq!(display_url("https://example.com:443/a"), "example.com/a");
        // No port keeps the bare host.
        assert_eq!(display_url("https://example.com/a"), "example.com/a");
        // The classifier carries the same display through.
        let intent = classify_token("https://example.com:8443/a")
            .expect("port URL classifies");
        assert_eq!(intent.display, "example.com:8443/a");
        assert_eq!(intent.dedupe_key, "https://example.com:8443/a");
    }

    #[test]
    fn youtube_video_intents_canonicalize_and_keep_offset_warnings() {
        let video =
            classify_token("https://youtu.be/CikQoscoTsQ?si=share&t=83s")
                .expect("video URL classifies");
        assert_eq!(video.route_hint, RouteHint::Video);
        assert_eq!(video.route_hint.as_str(), "video");
        assert_eq!(
            video.cleaned,
            "https://www.youtube.com/watch?v=CikQoscoTsQ"
        );
        assert_eq!(video.dedupe_key, video.cleaned);
        assert_eq!(video.host, "youtube.com");
        assert_eq!(video.warning, None);

        let malformed = classify_token(
            "https://youtube.com/watch?v=CikQoscoTsQ&t=not-a-time",
        )
        .expect("video URL stays routable");
        assert_eq!(malformed.route_hint, RouteHint::Video);
        assert!(malformed.warning.is_some());

        for raw in [
            "https://youtube.com/clip/xyz",
            "https://youtube.com/playlist?list=PLx",
            "https://youtube.com/@creator",
            "https://music.youtube.com/watch?v=CikQoscoTsQ",
            "https://youtube-nocookie.com/watch?v=CikQoscoTsQ",
        ] {
            let intent = classify_token(raw).expect("YouTube URL classifies");
            assert_eq!(intent.route_hint, RouteHint::Article, "{raw}");
            assert!(
                !super::super::policy::UrlRoutingPolicy::default().admits(
                    &intent,
                    super::super::policy::RoutingEntry::Capture
                ),
                "{raw}"
            );
        }
    }

    #[test]
    fn display_elides_long_urls() {
        let long = format!("https://example.com/{}", "a".repeat(80));
        let intent = classify_token(&long).expect("long classifies");
        assert!(intent.display.chars().count() <= 60);
        assert!(intent.display.contains('…'));
    }

    #[test]
    fn url_list_lines_are_lexical() {
        assert!(is_url_list_line("https://example.com/a"));
        assert!(is_url_list_line("HTTP://example.com/a"));
        assert!(is_url_list_line("<https://example.com/a>"));
        // Lexical only: hosts that classify_token rejects still count.
        assert!(is_url_list_line("http://go/x"));
        assert!(!is_url_list_line("  https://example.com/a"));
        assert!(!is_url_list_line("https://example.com/a b"));
        assert!(!is_url_list_line("example.com"));
        assert!(!is_url_list_line(""));
        assert!(!is_url_list_line("ftp://example.com/a"));
    }
}
