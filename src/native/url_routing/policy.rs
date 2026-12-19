//! Routing policy: per-entry-point toggles and host exclusions.
//!
//! Missing keys take the defaults. A configured `exclude_hosts` list
//! replaces the defaults; an empty list excludes nothing.

use crate::native::{
    config::{self, ConfigError},
    highlights_ref::{
        audible::AudibleLink, spotify::SpotifyLink, youtube::YouTubeLink,
    },
};

use super::UrlIntent;

/// Where a URL was seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoutingEntry {
    Capture,
    Gkeep,
}

/// Default excluded hosts: reminders, tools, or login-walled pages.
pub(crate) const DEFAULT_EXCLUDE_HOSTS: &[&str] = &[
    "google.com",
    "googleplex.com",
    "github.com",
    "x.com",
    "twitter.com",
];

/// Effective routing policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UrlRoutingPolicy {
    pub(crate) capture: bool,
    pub(crate) gkeep: bool,
    pub(crate) exclude_hosts: Vec<String>,
}

impl Default for UrlRoutingPolicy {
    fn default() -> Self {
        Self {
            capture: true,
            gkeep: true,
            exclude_hosts: DEFAULT_EXCLUDE_HOSTS
                .iter()
                .map(|host| host.to_string())
                .collect(),
        }
    }
}

impl UrlRoutingPolicy {
    /// Load the policy from the config file at `config_path()`.
    /// A missing file gives the defaults; an unreadable or invalid
    /// file is an error, and callers turn routing off with a warning.
    pub(crate) fn load() -> Result<Self, ConfigError> {
        let highlights =
            config::load_highlights_config(&config::config_path())?;
        Ok(Self::from_highlights(&highlights))
    }

    /// Build the policy from loaded highlight config values.
    pub(crate) fn from_highlights(
        highlights: &config::HighlightsConfig,
    ) -> Self {
        Self {
            capture: highlights.url_routing_capture().unwrap_or(true),
            gkeep: highlights.url_routing_gkeep().unwrap_or(true),
            exclude_hosts: highlights.url_routing_exclude_hosts().map_or_else(
                || {
                    DEFAULT_EXCLUDE_HOSTS
                        .iter()
                        .map(|host| host.to_string())
                        .collect()
                },
                |hosts| hosts.to_vec(),
            ),
        }
    }

    /// Whether `intent` is admitted for `entry`: the entry toggle is
    /// on, the host matches no exclusion (each entry matches the host
    /// and every subdomain), a Spotify link names an episode or is a
    /// short link, and an Audible link names a book. Non-episode Spotify
    /// links, non-book Audible links, Amazon product pages, and unsupported
    /// YouTube links stay ordinary items, as do explicitly excluded hosts.
    pub(crate) fn admits(
        &self,
        intent: &UrlIntent,
        entry: RoutingEntry,
    ) -> bool {
        let enabled = match entry {
            RoutingEntry::Capture => self.capture,
            RoutingEntry::Gkeep => self.gkeep,
        };
        if !enabled {
            return false;
        }
        if SpotifyLink::parse(&intent.cleaned)
            .is_some_and(|link| !link.is_routable())
        {
            return false;
        }
        if AudibleLink::parse(&intent.cleaned)
            .is_some_and(|link| !link.is_routable())
        {
            return false;
        }
        if crate::native::highlights_ref::youtube::is_youtube_host(
            &intent.source_host,
        ) && YouTubeLink::parse(&intent.original)
            .is_some_and(|link| link.video().is_none())
        {
            return false;
        }
        !self.is_excluded(&intent.host)
            && !self.is_excluded(&intent.source_host)
    }

    fn is_excluded(&self, host: &str) -> bool {
        let host = host.to_lowercase();
        self.exclude_hosts
            .iter()
            .any(|entry| host == *entry || host.ends_with(&format!(".{entry}")))
    }
}

/// Normalize one `exclude_hosts` entry: lowercased, with any scheme,
/// leading `www.`, or trailing `.` or `/` stripped. Returns `None`
/// when nothing remains.
pub(crate) fn normalize_exclude_host(raw: &str) -> Option<String> {
    let mut text = raw.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    if let Some((_, after)) = text.split_once("://") {
        text = after.to_string();
    }
    // Keep only the host part when a path was included.
    if let Some((host, _)) = text.split_once('/') {
        text = host.to_string();
    }
    // Strip a port when present (a bare `host:port` entry).
    if let Some((host, _)) = text.split_once(':') {
        text = host.to_string();
    }
    if let Some(stripped) = text.strip_prefix("www.") {
        text = stripped.to_string();
    }
    text = text.trim_end_matches('.').to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent_for(host: &str) -> UrlIntent {
        UrlIntent {
            original: format!("https://{host}/a"),
            cleaned: format!("https://{host}/a"),
            dedupe_key: format!("https://{host}/a"),
            host: host.to_string(),
            source_host: host.to_string(),
            display: format!("{host}/a"),
            route_hint: super::super::intent::RouteHint::Article,
            warning: None,
        }
    }

    #[test]
    fn defaults_cover_the_plan_list() {
        let policy = UrlRoutingPolicy::default();
        assert!(policy.capture);
        assert!(policy.gkeep);
        assert_eq!(
            policy.exclude_hosts,
            DEFAULT_EXCLUDE_HOSTS
                .iter()
                .map(|host| host.to_string())
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    fn subdomain_matching() {
        let policy = UrlRoutingPolicy::default();
        assert!(!policy.is_excluded("youtube.com"));
        assert!(!policy.is_excluded("m.youtube.com"));
        assert!(!policy.is_excluded("www.youtube.com"));
        assert!(!policy.is_excluded("notyoutube.com"));
        assert!(!policy.is_excluded("example.com"));
    }

    #[test]
    fn spotify_admits_episodes_and_short_links_only() {
        let policy = UrlRoutingPolicy::default();
        let id = "4UgVFWty2I8hGAgSvT7pjC";
        for raw in [
            format!("https://open.spotify.com/episode/{id}?si=x"),
            "https://spotify.link/AbCdEf123".to_string(),
        ] {
            let intent = super::super::classify_token(&raw).expect("classify");
            assert!(policy.admits(&intent, RoutingEntry::Capture), "{raw}");
            assert!(policy.admits(&intent, RoutingEntry::Gkeep), "{raw}");
        }
        for raw in [
            format!("https://open.spotify.com/show/{id}"),
            format!("https://open.spotify.com/track/{id}"),
            format!("https://open.spotify.com/audiobook/{id}"),
            "https://open.spotify.com/user/someone".to_string(),
            "https://open.spotify.com/search/podcasts".to_string(),
            format!("https://open.spotify.com/episode/{}", &id[..21]),
        ] {
            let intent = super::super::classify_token(&raw).expect("classify");
            assert!(!policy.admits(&intent, RoutingEntry::Capture), "{raw}");
            assert!(!policy.admits(&intent, RoutingEntry::Gkeep), "{raw}");
        }
    }

    #[test]
    fn youtube_admits_single_videos_and_honors_original_host_exclusions() {
        let policy = UrlRoutingPolicy::default();
        for raw in [
            "https://youtube.com/watch?v=CikQoscoTsQ",
            "https://youtu.be/CikQoscoTsQ",
            "https://youtube.com/shorts/CikQoscoTsQ",
        ] {
            let intent = super::super::classify_token(raw).expect("classify");
            assert_eq!(
                intent.route_hint,
                super::super::intent::RouteHint::Video
            );
            assert!(policy.admits(&intent, RoutingEntry::Capture), "{raw}");
            assert!(policy.admits(&intent, RoutingEntry::Gkeep), "{raw}");
        }
        for raw in [
            "https://youtube.com/@creator",
            "https://youtube.com/clip/xyz",
            "https://youtube.com/playlist?list=PLx",
            "https://music.youtube.com/watch?v=CikQoscoTsQ",
        ] {
            let intent = super::super::classify_token(raw).expect("classify");
            assert!(!policy.admits(&intent, RoutingEntry::Capture), "{raw}");
        }
        let mut explicit = UrlRoutingPolicy::default();
        explicit.exclude_hosts = vec!["youtu.be".to_string()];
        let intent =
            super::super::classify_token("https://youtu.be/CikQoscoTsQ")
                .expect("classify");
        assert!(!explicit.admits(&intent, RoutingEntry::Capture));
    }

    #[test]
    fn audible_admits_books_only() {
        let policy = UrlRoutingPolicy::default();
        for raw in [
            "https://www.audible.com/pd/1250834384".to_string(),
            "https://m.audible.co.uk/pd/Some-Book/1473564956?source_code=x#frag"
                .to_string(),
            "https://www.audible.com/webplayer?asin=1250834384".to_string(),
        ] {
            let intent = super::super::classify_token(&raw).expect("classify");
            assert_eq!(
                intent.route_hint,
                super::super::intent::RouteHint::Audiobook,
                "{raw}"
            );
            assert!(policy.admits(&intent, RoutingEntry::Capture), "{raw}");
            assert!(policy.admits(&intent, RoutingEntry::Gkeep), "{raw}");
        }
        for raw in [
            "https://www.audible.com/author/X/B0012345678",
            "https://www.audible.com/series/X/B0012345678",
            "https://www.audible.com/search?keywords=x",
            "https://www.audible.com/library/titles",
            "https://www.audible.com/podcast/xyz",
            "https://www.amazon.com/dp/B08XZY5ZF7",
            "https://www.amazon.co.uk/gp/product/1473564956",
        ] {
            let intent = super::super::classify_token(raw).expect("classify");
            assert!(!policy.admits(&intent, RoutingEntry::Capture), "{raw}");
            assert!(!policy.admits(&intent, RoutingEntry::Gkeep), "{raw}");
        }
    }

    #[test]
    fn empty_list_excludes_nothing() {
        let policy = UrlRoutingPolicy {
            capture: true,
            gkeep: true,
            exclude_hosts: Vec::new(),
        };
        let video = super::super::classify_token(
            "https://youtube.com/watch?v=CikQoscoTsQ",
        )
        .expect("video URL classifies");
        assert!(policy.admits(&video, RoutingEntry::Capture));
    }

    #[test]
    fn toggles_gate_entries_independently() {
        let policy = UrlRoutingPolicy {
            capture: false,
            gkeep: true,
            exclude_hosts: Vec::new(),
        };
        assert!(
            !policy.admits(&intent_for("example.com"), RoutingEntry::Capture)
        );
        assert!(policy.admits(&intent_for("example.com"), RoutingEntry::Gkeep));
    }

    #[test]
    fn normalization_strips_scheme_www_and_dot() {
        assert_eq!(
            normalize_exclude_host("HTTPS://WWW.Example.COM./"),
            Some("example.com".to_string()),
        );
        assert_eq!(normalize_exclude_host("  "), None);
        assert_eq!(normalize_exclude_host("www."), None);
    }

    #[test]
    fn invalid_yaml_is_an_error() {
        let error = config::parse_highlights_config(
            "highlights:\n  url_routing:\n    capture: \"yes\"\n",
            std::path::Path::new("/config.yml"),
        )
        .expect_err("mistyped capture is invalid");
        assert!(error_message(&error).contains("/config.yml"));
    }

    #[test]
    fn overrides_and_empty_list() {
        let config = config::parse_highlights_config(
            "highlights:\n  url_routing:\n    capture: false\n    exclude_hosts: []\n",
            std::path::Path::new("/config.yml"),
        )
        .expect("overrides parse");
        let policy = UrlRoutingPolicy::from_highlights(&config);
        assert!(!policy.capture);
        assert!(policy.gkeep);
        assert!(policy.exclude_hosts.is_empty());
    }

    fn error_message(error: &ConfigError) -> String {
        match error {
            ConfigError::Read(message) | ConfigError::Invalid(message) => {
                message.clone()
            }
        }
    }
}
