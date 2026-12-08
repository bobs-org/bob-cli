//! Audible link identity for references, capture, and Keep.
//!
//! [`AudibleLink::parse`] is pure: it recognizes the eleven Audible
//! marketplace hosts (with an optional `www.` or `m.` prefix) and the
//! matching Amazon product hosts (with an optional `www.` or `smile.`
//! prefix), and returns `None` for everything else, which keeps today's
//! routes. Book paths (`/pd/<slug>/<ASIN>`, `/pd/<ASIN>`,
//! `/ac/<…>/<ASIN>`, `/webplayer?asin=<ASIN>`) name a book; an ASIN is 10
//! ASCII alphanumerics with at least one digit and normalizes to
//! uppercase (a lowercase ASIN gets an HTTP 200 empty stub from Audible).
//! Every other path on a marketplace host parses as a non-book kind, and
//! Amazon product pages (`/dp/<ASIN>`, `/<slug>/dp/<ASIN>`,
//! `/gp/product/<ASIN>`) parse as [`AudibleLink::AmazonProduct`].
//! `help.audible.com` and other subdomains stay ordinary articles:
//! the host must match exactly after the optional prefix.
//!
//! Every spelling of one book shares `https://www.<host>/pd/<ASIN>` as
//! its cleaned URL and dedupe key (query and fragment dropped,
//! `m.` becomes `www.`).

/// One marketplace code plus its store host.
struct Marketplace {
    code: &'static str,
    host: &'static str,
}

/// The eleven Audible marketplaces. `us` is `audible.com`.
const MARKETPLACES: &[Marketplace] = &[
    Marketplace {
        code: "us",
        host: "audible.com",
    },
    Marketplace {
        code: "uk",
        host: "audible.co.uk",
    },
    Marketplace {
        code: "ca",
        host: "audible.ca",
    },
    Marketplace {
        code: "au",
        host: "audible.com.au",
    },
    Marketplace {
        code: "de",
        host: "audible.de",
    },
    Marketplace {
        code: "fr",
        host: "audible.fr",
    },
    Marketplace {
        code: "jp",
        host: "audible.co.jp",
    },
    Marketplace {
        code: "it",
        host: "audible.it",
    },
    Marketplace {
        code: "es",
        host: "audible.es",
    },
    Marketplace {
        code: "in",
        host: "audible.in",
    },
    Marketplace {
        code: "br",
        host: "audible.com.br",
    },
];

/// Every marketplace code, for `audible:<ASIN>` expansion.
pub(crate) const MARKETPLACE_CODES: &[&str] = &[
    "us", "uk", "ca", "au", "de", "fr", "jp", "it", "es", "in", "br",
];

/// The matching Amazon store hosts.
const AMAZON_HOSTS: &[&str] = &[
    "amazon.com",
    "amazon.co.uk",
    "amazon.ca",
    "amazon.com.au",
    "amazon.de",
    "amazon.fr",
    "amazon.co.jp",
    "amazon.it",
    "amazon.es",
    "amazon.in",
    "amazon.com.br",
];

/// A parsed Audible or Amazon link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AudibleLink {
    /// A link naming one book: its marketplace and uppercased ASIN.
    Book {
        code: &'static str,
        host: &'static str,
        asin: String,
    },
    /// Any other path on a marketplace host.
    NonBook {
        kind: AudibleNonBookKind,
        url: String,
    },
    /// An Amazon product page (never a reference).
    AmazonProduct { url: String, asin: String },
}

/// The kind of non-book Audible path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudibleNonBookKind {
    Author,
    Series,
    Other,
}

impl AudibleLink {
    /// Parse `raw` as an Audible or Amazon-product link. `None` means it
    /// is neither and stays on today's routes.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        let url = url::Url::parse(raw).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let host_raw = url.host_str()?.to_ascii_lowercase();
        if let Some((code, host)) = audible_marketplace(&host_raw) {
            return Some(parse_audible_path(&url, raw, code, host));
        }
        if amazon_store_host(&host_raw).is_some() {
            return parse_amazon_path(&url, raw);
        }
        None
    }

    /// The canonical `https://www.<host>/pd/<ASIN>` for a book link;
    /// `None` for non-book Audible paths and Amazon product pages.
    pub(crate) fn canonical_url(&self) -> Option<String> {
        match self {
            Self::Book { host, asin, .. } => {
                Some(format!("https://www.{host}/pd/{asin}"))
            }
            Self::NonBook { .. } | Self::AmazonProduct { .. } => None,
        }
    }

    /// Whether capture and Keep may queue this link as a reference job:
    /// book links only. Every other Audible path and Amazon product
    /// page stays an ordinary item.
    pub(crate) fn is_routable(&self) -> bool {
        matches!(self, Self::Book { .. })
    }

    /// The teaching refusal for anything that is not one book, with
    /// `url` as the link to name. `None` for book links.
    pub(crate) fn refusal(&self, url: &str) -> Option<AudibleRefusal> {
        match self {
            Self::Book { .. } => None,
            Self::NonBook { kind, .. } => Some(match kind {
                AudibleNonBookKind::Author => AudibleRefusal {
                    message: format!(
                        "Audible author pages are not references: {url}"
                    ),
                    hint: "share one book's link from the Audible app (⋯ → Share)",
                },
                AudibleNonBookKind::Series => AudibleRefusal {
                    message: format!(
                        "Audible series are not references: {url}"
                    ),
                    hint: "capture each book by its own link",
                },
                AudibleNonBookKind::Other => AudibleRefusal {
                    message: format!("not an Audible book link: {url}"),
                    hint: "share the book's link (audible.com/pd/…), or find it with bob audible search <title>",
                },
            }),
            Self::AmazonProduct { .. } => Some(AudibleRefusal {
                message: format!(
                    "Amazon product pages are not references: {url}"
                ),
                hint: "for an audiobook, share its link from the Audible app (audible.com/pd/…); for a print book, file your own Markdown with -t books, or find it with bob audible search <title>",
            }),
        }
    }
}

/// A refusal's `error:` and `hint:` text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AudibleRefusal {
    pub(crate) message: String,
    pub(crate) hint: &'static str,
}

impl AudibleRefusal {
    /// The `message\nhint: hint` body the error renderers expect.
    pub(crate) fn render(&self) -> String {
        format!("{}\nhint: {}", self.message, self.hint)
    }
}

/// `--listen` refusal for any Audible TARGET.
pub(crate) fn listen_refusal() -> AudibleRefusal {
    AudibleRefusal {
        message: "--listen does not apply to Audible books: the book is already audio".to_string(),
        hint: "drop -L; listen in the Audible app",
    }
}

/// `--html` refusal for any Audible TARGET.
pub(crate) fn html_refusal() -> AudibleRefusal {
    AudibleRefusal {
        message: "--html does not apply to Audible links: bob reads books from Audible's public catalog".to_string(),
        hint: "drop -H",
    }
}

/// Refusal for an Audible link among several create TARGETs.
pub(crate) fn collection_refusal(url: &str) -> AudibleRefusal {
    AudibleRefusal {
        message: format!("Audible books are captured one at a time: {url}"),
        hint: "run bob ref create once per book",
    }
}

/// The `%l` hint for an Audible book: books are already audio, so the
/// marker is ignored on queued and unchanged items alike.
pub(crate) fn listen_ignored_hint() -> String {
    "Audible books are already audio · %l ignored · listen in the Audible app"
        .to_string()
}

/// The canonical URL for any Audible book spelling, or `None` when
/// `raw` names no book.
pub(crate) fn canonical_entity_url(raw: &str) -> Option<String> {
    AudibleLink::parse(raw)?.canonical_url()
}

/// The `(code, uppercase ASIN)` identity for any Audible book spelling,
/// or `None` when `raw` names no book.
pub(crate) fn book_identity(raw: &str) -> Option<(String, String)> {
    match AudibleLink::parse(raw)? {
        AudibleLink::Book { code, asin, .. } => Some((code.to_string(), asin)),
        AudibleLink::NonBook { .. } | AudibleLink::AmazonProduct { .. } => None,
    }
}

/// The stored `audible:<code>:<ASIN>` key for one book identity.
pub(crate) fn audible_key(code: &str, asin: &str) -> String {
    format!(
        "audible:{}:{}",
        code.to_ascii_lowercase(),
        asin.to_ascii_uppercase()
    )
}

/// The store host for a marketplace code (`us` becomes
/// `audible.com`), or `None` for an unknown code.
pub(crate) fn store_host_for_code(code: &str) -> Option<&'static str> {
    MARKETPLACES
        .iter()
        .find(|market| market.code.eq_ignore_ascii_case(code))
        .map(|market| market.host)
}

/// The catalog API host for a marketplace code (`us` becomes
/// `api.audible.com`), or `None` for an unknown code.
pub(crate) fn api_host_for_code(code: &str) -> Option<String> {
    store_host_for_code(code).map(|host| format!("api.{host}"))
}

/// One ranked book from a public catalog search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchHit {
    pub asin: String,
    pub marketplace: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub authors: Vec<String>,
    pub narrators: Vec<String>,
    pub duration_minutes: Option<u64>,
    pub released: Option<String>,
    pub canonical_url: String,
}

/// The public catalog search URL for `keywords` on marketplace `code`.
pub(crate) fn search_url(
    code: &str,
    keywords: &str,
    num_results: u64,
) -> Option<String> {
    let api_host = api_host_for_code(code)?;
    let encoded: String =
        url::form_urlencoded::byte_serialize(keywords.as_bytes()).collect();
    Some(format!(
        "https://{api_host}/1.0/catalog/products?keywords={encoded}&num_results={num_results}&products_sort_by=Relevance&response_groups=contributors,product_attrs,media"
    ))
}

/// Parse a catalog search body (`{products:[…]}`) into books, dropping
/// series and podcasts. `None` when the body is not JSON with a
/// `products` array, or when `marketplace` is unknown.
pub(crate) fn parse_search_hits(
    body: &str,
    marketplace: &str,
) -> Option<Vec<SearchHit>> {
    let host = store_host_for_code(marketplace)?;
    let marketplace = marketplace.to_ascii_lowercase();
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    let products = parsed.get("products")?.as_array()?;
    Some(
        products
            .iter()
            .filter_map(|product| parse_search_hit(product, &marketplace, host))
            .collect(),
    )
}

const DROPPED_DELIVERY_TYPES: &[&str] =
    &["BookSeries", "PodcastParent", "PodcastEpisode"];

fn parse_search_hit(
    product: &serde_json::Value,
    marketplace: &str,
    host: &str,
) -> Option<SearchHit> {
    let delivery = product
        .get("content_delivery_type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if DROPPED_DELIVERY_TYPES.contains(&delivery) {
        return None;
    }
    let asin = product
        .get("asin")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| is_asin(value))?;
    let asin = asin.to_ascii_uppercase();
    let title = search_text(product.get("title"))?;
    Some(SearchHit {
        canonical_url: format!("https://www.{host}/pd/{asin}"),
        subtitle: search_text(product.get("subtitle")),
        authors: search_people(product.get("authors")),
        narrators: search_people(product.get("narrators")),
        duration_minutes: product
            .get("runtime_length_min")
            .and_then(serde_json::Value::as_u64),
        released: search_year(product),
        marketplace: marketplace.to_string(),
        asin,
        title,
    })
}

fn search_text(value: Option<&serde_json::Value>) -> Option<String> {
    value
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn search_people(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| search_text(item.get("name")))
                .collect()
        })
        .unwrap_or_default()
}

fn search_year(product: &serde_json::Value) -> Option<String> {
    product
        .get("release_date")
        .or_else(|| product.get("issue_date"))
        .and_then(serde_json::Value::as_str)
        .and_then(|raw| {
            let year = raw.trim().get(..4)?;
            if year.len() == 4 && year.bytes().all(|byte| byte.is_ascii_digit())
            {
                Some(year.to_string())
            } else {
                None
            }
        })
}

/// The identity keys an `audible:` query looks up: one key for
/// `audible:<code>:<ASIN>`, every marketplace's key for a bare
/// `audible:<ASIN>`. `None` when `query` is not an `audible:` query.
pub(crate) fn parse_audible_query(query: &str) -> Option<Vec<String>> {
    let trimmed = query.trim();
    let rest = trimmed
        .get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case("audible:"))?;
    let _ = rest;
    let bare = trimmed[8..].trim();
    if bare.is_empty() || bare.contains(char::is_whitespace) {
        return None;
    }
    if let Some((code, asin)) = bare.split_once(':') {
        let code = code.trim();
        let asin = asin.trim();
        if asin.contains(':') || asin.contains(char::is_whitespace) {
            return None;
        }
        let host = MARKETPLACES
            .iter()
            .find(|market| market.code.eq_ignore_ascii_case(code))?;
        if !is_asin(asin) {
            return None;
        }
        return Some(vec![audible_key(host.code, &asin.to_ascii_uppercase())]);
    }
    if !is_asin(bare) {
        return None;
    }
    let asin = bare.to_ascii_uppercase();
    Some(
        MARKETPLACE_CODES
            .iter()
            .map(|code| audible_key(code, &asin))
            .collect(),
    )
}

/// Normalize a single `bob ref create` TARGET once, before preflight and
/// every syntactic URL step, so later steps see the canonical
/// `https://www.<host>/pd/<ASIN>` URL. Returns `Ok(None)` when `raw`
/// is not an Audible or Amazon-product link.
///
/// `-L` and `-H` refuse for any Audible link, then anything that is not
/// one book refuses with its teaching hint (exit 2).
pub(super) fn prepare_create_target(
    raw: &str,
    listen: bool,
    html: bool,
) -> super::Result<Option<String>> {
    let raw = raw.trim();
    let Some(link) = AudibleLink::parse(raw) else {
        return Ok(None);
    };
    let usage = |refusal: AudibleRefusal| {
        super::CommandError::new(refusal.render()).with_exit_code(2)
    };
    if listen {
        return Err(usage(listen_refusal()));
    }
    if html {
        return Err(usage(html_refusal()));
    }
    if let Some(refusal) = link.refusal(raw) {
        return Err(usage(refusal));
    }
    Ok(link.canonical_url())
}

/// Match an Audible marketplace host exactly after stripping one
/// optional `www.` or `m.` prefix. Returns the static code and host.
fn audible_marketplace(host: &str) -> Option<(&'static str, &'static str)> {
    let stripped = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("m."))
        .unwrap_or(host);
    MARKETPLACES
        .iter()
        .find(|market| market.host == stripped)
        .map(|market| (market.code, market.host))
}

/// Match an Amazon store host exactly after stripping one optional
/// `www.` or `smile.` prefix.
fn amazon_store_host(host: &str) -> Option<&'static str> {
    let stripped = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("smile."))
        .unwrap_or(host);
    AMAZON_HOSTS
        .iter()
        .find(|known| **known == stripped)
        .copied()
}

/// An ASIN is 10 ASCII alphanumerics with at least one digit, covering
/// both the `B0…` and ISBN-10 shapes.
fn is_asin(value: &str) -> bool {
    value.len() == 10
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
        && value.bytes().any(|byte| byte.is_ascii_digit())
}

/// Split a URL path into its non-empty segments.
fn path_segments(url: &url::Url) -> Vec<String> {
    url.path()
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// Parse an Audible-host URL as a book or a non-book kind.
fn parse_audible_path(
    url: &url::Url,
    raw: &str,
    code: &'static str,
    host: &'static str,
) -> AudibleLink {
    let segments = path_segments(url);
    if let Some(asin) = book_asin(url, &segments) {
        return AudibleLink::Book { code, host, asin };
    }
    let kind = match segments.first().map(|first| first.to_ascii_lowercase()) {
        Some(first) if first == "author" => AudibleNonBookKind::Author,
        Some(first) if first == "series" => AudibleNonBookKind::Series,
        _ => AudibleNonBookKind::Other,
    };
    AudibleLink::NonBook {
        kind,
        url: raw.to_string(),
    }
}

/// The uppercased ASIN for Audible book paths, or `None`.
fn book_asin(url: &url::Url, segments: &[String]) -> Option<String> {
    if segments.len() == 2
        && segments[0].eq_ignore_ascii_case("pd")
        && is_asin(&segments[1])
    {
        return Some(segments[1].to_ascii_uppercase());
    }
    if segments.len() == 3
        && segments[0].eq_ignore_ascii_case("pd")
        && !segments[1].is_empty()
        && is_asin(&segments[2])
    {
        return Some(segments[2].to_ascii_uppercase());
    }
    if !segments.is_empty()
        && segments[0].eq_ignore_ascii_case("ac")
        && segments.len() >= 2
        && let Some(last) = segments.last()
        && is_asin(last)
    {
        return Some(last.to_ascii_uppercase());
    }
    if segments.len() == 1
        && segments[0].eq_ignore_ascii_case("webplayer")
        && let Some(asin) = webplayer_asin(url)
    {
        return Some(asin);
    }
    None
}

/// The `asin` query value of a `/webplayer` URL, uppercased.
fn webplayer_asin(url: &url::Url) -> Option<String> {
    for (name, value) in url.query_pairs() {
        if name.eq_ignore_ascii_case("asin") {
            let asin = value.trim().to_string();
            if is_asin(&asin) {
                return Some(asin.to_ascii_uppercase());
            }
            return None;
        }
    }
    None
}

/// Parse an Amazon-host URL as a product page; `None` when it is any
/// other Amazon page (which stays on today's routes).
fn parse_amazon_path(url: &url::Url, raw: &str) -> Option<AudibleLink> {
    let segments = path_segments(url);
    // `/dp/<ASIN>` names the product at index 1; `/<slug>/dp/<ASIN>`
    // and `/gp/product/<ASIN>` name it at index 2 (trailing segments,
    // such as `/ref=…`, are ignored).
    let index = if segments.len() >= 2
        && segments[0].eq_ignore_ascii_case("dp")
        && is_asin(&segments[1])
    {
        1
    } else if segments.len() >= 3
        && is_asin(&segments[2])
        && (segments[1].eq_ignore_ascii_case("dp")
            || segments[0].eq_ignore_ascii_case("gp")
                && segments[1].eq_ignore_ascii_case("product"))
    {
        2
    } else {
        return None;
    };
    Some(AudibleLink::AmazonProduct {
        url: raw.to_string(),
        asin: segments[index].to_ascii_uppercase(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASIN: &str = "1250834384";
    const CANONICAL: &str = "https://www.audible.com/pd/1250834384";

    fn book(code: &'static str, host: &'static str, asin: &str) -> AudibleLink {
        AudibleLink::Book {
            code,
            host,
            asin: asin.to_string(),
        }
    }

    #[test]
    fn every_marketplace_parses_and_canonicalizes() {
        for market in MARKETPLACES {
            let asin = ASIN;
            let raw = format!("https://{}/pd/{asin}", market.host);
            assert_eq!(
                AudibleLink::parse(&raw),
                Some(book(market.code, market.host, asin)),
                "{raw}"
            );
            let link = AudibleLink::parse(&raw).expect("book parses");
            let expected = format!("https://www.{}/pd/{asin}", market.host);
            assert_eq!(
                link.canonical_url().as_deref(),
                Some(expected.as_str())
            );
            assert_eq!(
                canonical_entity_url(&raw).as_deref(),
                Some(expected.as_str())
            );
            assert_eq!(
                book_identity(&raw),
                Some((market.code.to_string(), asin.to_string()))
            );
            assert!(link.is_routable());
            assert!(link.refusal(&raw).is_none());
        }
    }

    #[test]
    fn host_prefixes_and_book_paths_parse() {
        for raw in [
            format!("https://www.audible.com/pd/{ASIN}"),
            format!("https://m.audible.com/pd/{ASIN}"),
            format!("https://audible.com/pd/{ASIN}"),
            format!("https://WWW.AUDIBLE.COM/pd/{ASIN}"),
            format!("https://www.audible.com/pd/some-slug/{ASIN}"),
            format!("https://www.audible.com/pd/{ASIN}/"),
            format!("https://www.audible.com/ac/x/{ASIN}"),
            format!("https://www.audible.com/ac/{ASIN}"),
            format!("https://www.audible.com/webplayer?asin={ASIN}"),
            format!(
                "https://www.audible.com/webplayer?asin={}&source_code=xyz",
                ASIN.to_ascii_lowercase()
            ),
        ] {
            assert_eq!(
                AudibleLink::parse(&raw),
                Some(book("us", "audible.com", ASIN)),
                "{raw}"
            );
            assert_eq!(canonical_entity_url(&raw).as_deref(), Some(CANONICAL));
        }
    }

    #[test]
    fn lowercase_asins_uppercase_and_tracking_is_dropped() {
        let lower = "b08xzy5zf7";
        let raw = format!(
            "https://m.audible.co.uk/pd/some-title/{lower}?source_code=AUDORAPV9230419&pf_rd_p=x&qid=1#frag"
        );
        let link = AudibleLink::parse(&raw).expect("book parses");
        assert_eq!(link, book("uk", "audible.co.uk", "B08XZY5ZF7"));
        assert_eq!(
            link.canonical_url().as_deref(),
            Some("https://www.audible.co.uk/pd/B08XZY5ZF7")
        );
    }

    #[test]
    fn subdomains_and_other_hosts_are_not_audible() {
        for raw in [
            "https://help.audible.com/episode/abc",
            "https://www.help.audible.com/pd/1250834384",
            "https://audible.com.evil.com/pd/1250834384",
            "https://example.com/pd/1250834384",
            "https://www.audible.com.evil.com/pd/1250834384",
        ] {
            assert_eq!(AudibleLink::parse(raw), None, "{raw}");
            assert_eq!(canonical_entity_url(raw), None);
        }
    }

    #[test]
    fn non_book_paths_parse_with_kinds() {
        let author = "https://www.audible.com/author/Oliver-Burkeman/B001";
        assert!(matches!(
            AudibleLink::parse(author),
            Some(AudibleLink::NonBook {
                kind: AudibleNonBookKind::Author,
                ..
            })
        ));
        let series = "https://www.audible.com/series/My-Series/B012345678";
        assert!(matches!(
            AudibleLink::parse(series),
            Some(AudibleLink::NonBook {
                kind: AudibleNonBookKind::Series,
                ..
            })
        ));
        for raw in [
            "https://www.audible.com/search?keywords=productivity",
            "https://www.audible.com/library/titles",
            "https://www.audible.com/wl",
            "https://www.audible.com/wishlist",
            "https://www.audible.com/podcast/xyz",
            "https://www.audible.com/foo/bar",
            "https://www.audible.com/",
            "https://www.audible.com/webplayer",
            "https://www.audible.com/webplayer?foo=bar",
        ] {
            assert!(
                matches!(
                    AudibleLink::parse(raw),
                    Some(AudibleLink::NonBook {
                        kind: AudibleNonBookKind::Other,
                        ..
                    })
                ),
                "{raw}"
            );
            let link = AudibleLink::parse(raw).expect("non-book parses");
            assert!(!link.is_routable());
            assert!(link.canonical_url().is_none());
            assert!(link.refusal(raw).is_some());
        }
    }

    #[test]
    fn amazon_product_pages_parse_and_other_amazon_pages_do_not() {
        for raw in [
            "https://www.amazon.com/dp/B08XZY5ZF7",
            "https://amazon.com/Some-Book/dp/B08XZY5ZF7",
            "https://smile.amazon.com/dp/b08xzy5zf7",
            "https://www.amazon.co.uk/gp/product/1473564956",
            "https://www.amazon.co.jp/Some/dp/1250834384/ref=sr_1_1",
        ] {
            assert!(
                matches!(
                    AudibleLink::parse(raw),
                    Some(AudibleLink::AmazonProduct { .. })
                ),
                "{raw}"
            );
            let link = AudibleLink::parse(raw).expect("product parses");
            assert!(!link.is_routable());
            assert!(link.canonical_url().is_none());
        }
        for raw in [
            "https://www.amazon.com/gp/cart/view.html",
            "https://www.amazon.com/s?k=books",
            "https://amazon.com/",
        ] {
            assert_eq!(AudibleLink::parse(raw), None, "{raw}");
        }
    }

    #[test]
    fn asin_edge_cases_refuse_as_non_books_or_reject() {
        // No digit: not an ASIN, so the /pd path is a non-book.
        let no_digit = "https://www.audible.com/pd/ABCDEFGHIJ";
        assert!(matches!(
            AudibleLink::parse(no_digit),
            Some(AudibleLink::NonBook { .. })
        ));
        // 9 and 11 characters: not ASINs.
        for raw in [
            "https://www.audible.com/pd/123456789",
            "https://www.audible.com/pd/12345678901",
            "https://www.audible.com/pd/12345!7890",
        ] {
            assert!(
                matches!(
                    AudibleLink::parse(raw),
                    Some(AudibleLink::NonBook { .. })
                ),
                "{raw}"
            );
        }
        // ISBN-10 shape with X check digit has no digit requirement
        // issue only when it lacks digits; a real ISBN-10 parses.
        assert_eq!(
            AudibleLink::parse("https://www.audible.com/pd/014310000X"),
            Some(book("us", "audible.com", "014310000X"))
        );
    }

    #[test]
    fn refusals_carry_teaching_hints() {
        let author = "https://www.audible.com/author/X/B001234567";
        let refusal = AudibleLink::parse(author)
            .expect("parses")
            .refusal(author)
            .expect("refuses");
        assert_eq!(
            refusal.message,
            format!("Audible author pages are not references: {author}")
        );
        assert!(refusal.hint.contains("Share"));
        let series = "https://www.audible.com/series/X/B001234567";
        let refusal = AudibleLink::parse(series)
            .expect("parses")
            .refusal(series)
            .expect("refuses");
        assert_eq!(
            refusal.message,
            format!("Audible series are not references: {series}")
        );
        let other = "https://www.audible.com/search?k=x";
        let refusal = AudibleLink::parse(other)
            .expect("parses")
            .refusal(other)
            .expect("refuses");
        assert_eq!(
            refusal.message,
            format!("not an Audible book link: {other}")
        );
        assert_eq!(
            refusal.hint,
            "share the book's link (audible.com/pd/…), or find it with bob audible search <title>"
        );
        let product = "https://www.amazon.com/dp/B08XZY5ZF7";
        let refusal = AudibleLink::parse(product)
            .expect("parses")
            .refusal(product)
            .expect("refuses");
        assert!(refusal
            .message
            .starts_with("Amazon product pages are not references:"));
        assert_eq!(
            refusal.hint,
            "for an audiobook, share its link from the Audible app (audible.com/pd/…); for a print book, file your own Markdown with -t books, or find it with bob audible search <title>"
        );
        assert_eq!(
            listen_refusal().message,
            "--listen does not apply to Audible books: the book is already audio"
        );
        assert_eq!(
            html_refusal().message,
            "--html does not apply to Audible links: bob reads books from Audible's public catalog"
        );
        assert_eq!(
            collection_refusal(CANONICAL).message,
            format!("Audible books are captured one at a time: {CANONICAL}")
        );
    }

    #[test]
    fn audible_queries_expand() {
        assert_eq!(
            parse_audible_query("audible:us:1250834384"),
            Some(vec!["audible:us:1250834384".to_string()])
        );
        assert_eq!(
            parse_audible_query("AUDIBLE:UK:1473564956"),
            Some(vec!["audible:uk:1473564956".to_string()])
        );
        let bare =
            parse_audible_query("audible:1250834384").expect("bare expands");
        assert_eq!(bare.len(), MARKETPLACE_CODES.len());
        assert!(bare.contains(&"audible:us:1250834384".to_string()));
        assert!(bare.contains(&"audible:uk:1250834384".to_string()));
        for bad in [
            "audible:us:short",
            "audible:zz:1250834384",
            "audible:",
            "audible:  ",
        ] {
            assert_eq!(parse_audible_query(bad), None, "{bad}");
        }
    }

    #[test]
    fn search_url_encodes_keywords_and_names_the_api_host() {
        assert_eq!(
            search_url("us", "four thousand weeks", 5).as_deref(),
            Some(
                "https://api.audible.com/1.0/catalog/products?keywords=four+thousand+weeks&num_results=5&products_sort_by=Relevance&response_groups=contributors,product_attrs,media"
            )
        );
        assert_eq!(
            search_url("uk", "atomic habits", 10).as_deref(),
            Some(
                "https://api.audible.co.uk/1.0/catalog/products?keywords=atomic+habits&num_results=10&products_sort_by=Relevance&response_groups=contributors,product_attrs,media"
            )
        );
        assert_eq!(search_url("zz", "x", 5), None);
    }

    #[test]
    fn parse_search_hits_keeps_books_and_drops_series_and_podcasts() {
        let body = r#"{
            "products": [
                {
                    "asin": "1250834384",
                    "title": "Four Thousand Weeks",
                    "subtitle": "Time Management for Mortals",
                    "authors": [{"name": "Oliver Burkeman"}],
                    "narrators": [{"name": "Oliver Burkeman"}],
                    "runtime_length_min": 373,
                    "release_date": "2021-08-10",
                    "content_delivery_type": "SinglePartBook"
                },
                {
                    "asin": "B08SERIES0",
                    "title": "A Series",
                    "content_delivery_type": "BookSeries"
                },
                {
                    "asin": "B08PODCAST",
                    "title": "A Podcast",
                    "content_delivery_type": "PodcastParent"
                },
                {
                    "asin": "not-an-asin",
                    "title": "Bad"
                },
                {
                    "asin": "B07D23CFG1",
                    "title": "Atomic Habits",
                    "issue_date": "2018-10-16"
                }
            ]
        }"#;
        let hits = parse_search_hits(body, "us").expect("parses");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].asin, "1250834384");
        assert_eq!(hits[0].marketplace, "us");
        assert_eq!(hits[0].title, "Four Thousand Weeks");
        assert_eq!(
            hits[0].subtitle.as_deref(),
            Some("Time Management for Mortals")
        );
        assert_eq!(hits[0].authors, vec!["Oliver Burkeman".to_string()]);
        assert_eq!(hits[0].narrators, vec!["Oliver Burkeman".to_string()]);
        assert_eq!(hits[0].duration_minutes, Some(373));
        assert_eq!(hits[0].released.as_deref(), Some("2021"));
        assert_eq!(hits[0].canonical_url, CANONICAL);
        assert_eq!(hits[1].asin, "B07D23CFG1");
        assert_eq!(hits[1].released.as_deref(), Some("2018"));
        assert_eq!(
            hits[1].canonical_url,
            "https://www.audible.com/pd/B07D23CFG1"
        );
        assert_eq!(parse_search_hits("{}", "us"), None);
        assert_eq!(parse_search_hits(r#"{"products":[]}"#, "zz"), None);
        assert_eq!(
            parse_search_hits(r#"{"products":[]}"#, "us"),
            Some(Vec::new())
        );
    }
}
