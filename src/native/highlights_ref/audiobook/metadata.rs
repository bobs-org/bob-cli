//! Audible book metadata, browserless.
//!
//! [`fetch_audiobook`] climbs a two-tier ladder over Audible's public
//! surfaces:
//!
//! 1. the catalog API
//!    (`https://api.<host>/1.0/catalog/products/<ASIN>?…`), which names
//!    the title, people, publisher, runtime, cover, series, genres, and
//!    rating;
//! 2. the product page (`https://www.<host>/pd/<ASIN>`) Schema.org
//!    `Audiobook` JSON-LD, used only when Tier 1 fails or stubs.
//!
//! A later tier fills only fields that are still empty, and every field
//! records the tier that filled it for dry-run reports. An HTTP 200
//! without a title, or with empty `asset_details` and no product
//! fields, is a stub (a lowercase ASIN gets an HTTP 200 empty stub
//! from Audible), and the ladder falls through. When neither tier
//! yields a real title the ladder fails closed: it writes nothing and
//! never falls through to the article engine. `content_delivery_type`
//! `BookSeries` and `PodcastParent`/`PodcastEpisode` refuse with
//! teaching hints before any of that.

use std::{collections::BTreeMap, fs, path::Path};

use chrono::NaiveDate;
use regex::Regex;
use scraper::{Html, Selector};
use serde_json::Value;
use std::sync::OnceLock;

use super::super::fetch::{fetch_url_capped, FetchError};
use super::{format_names, map_language, parse_iso8601_minutes};
use super::{FETCH_MAX_TIME_SECS, JSON_MAX_BYTES, PAGE_MAX_BYTES};
use crate::native::highlights_ref::podcast::{clean_line, strip_invisibles};

/// The tier that filled an [`AudiobookMetadata`] field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum FieldSource {
    Catalog,
    ProductPage,
}

impl FieldSource {
    /// The stable identifier: `audible_catalog` or
    /// `audible_product_page`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Catalog => "audible_catalog",
            Self::ProductPage => "audible_product_page",
        }
    }

    /// The report label, as in `title: … (Audible catalog)`.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Catalog => "Audible catalog",
            Self::ProductPage => "Audible product page",
        }
    }
}

/// A field of [`AudiobookMetadata`] whose source is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum AudiobookField {
    Title,
    Subtitle,
    Authors,
    Narrators,
    Publisher,
    Format,
    ReleaseDate,
    Duration,
    Language,
    Cover,
    Overview,
    Series,
    Genres,
    Rating,
}

/// A series one book belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeriesInfo {
    pub(crate) name: String,
    /// The book's place in the series, when Audible names one.
    pub(crate) sequence: Option<String>,
}

/// An overall listener rating.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rating {
    /// The average rating to one decimal, as the dossier prints it.
    pub(crate) average: f64,
    pub(crate) count: u64,
}

/// Everything the ladder learned about one book.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AudiobookMetadata {
    /// The uppercased ASIN.
    pub(crate) asin: String,
    /// The marketplace code (`us`, `uk`, …).
    pub(crate) code: String,
    /// `https://www.<host>/pd/<ASIN>`.
    pub(crate) canonical_url: String,
    pub(crate) title: String,
    /// The subtitle, which becomes the reference `summary`.
    pub(crate) subtitle: Option<String>,
    pub(crate) authors: Vec<String>,
    pub(crate) narrators: Vec<String>,
    pub(crate) publisher: Option<String>,
    /// `Unabridged`, `Abridged`, …
    pub(crate) format_type: Option<String>,
    pub(crate) release_date: Option<NaiveDate>,
    /// Whole minutes, as the dossier and frontmatter print them.
    pub(crate) duration_minutes: Option<u64>,
    /// The two-letter language code, e.g. `en`.
    pub(crate) language: Option<String>,
    /// The widest cover image URL the ladder found.
    pub(crate) cover_url: Option<String>,
    /// The publisher overview HTML with shouting, review, and upsell
    /// blocks dropped.
    pub(crate) overview_html: Option<String>,
    pub(crate) series: Option<SeriesInfo>,
    /// At most 3 leaf genres.
    pub(crate) genres: Vec<String>,
    pub(crate) rating: Option<Rating>,
    /// The tier that filled each present field.
    pub(crate) sources: BTreeMap<AudiobookField, FieldSource>,
    /// At most one warning naming what a fallback lost.
    pub(crate) warnings: Vec<String>,
}

impl AudiobookMetadata {
    /// The author byline: `A`, `A and B`, or `A, B, and C`.
    pub(crate) fn author_line(&self) -> Option<String> {
        format_names(&self.authors)
    }

    /// The narrator byline, in the same shape.
    pub(crate) fn narrator_line(&self) -> Option<String> {
        format_names(&self.narrators)
    }

    /// The tier that filled `field`, when it is present.
    pub(crate) fn source_of(
        &self,
        field: AudiobookField,
    ) -> Option<FieldSource> {
        self.sources.get(&field).copied()
    }

    /// The filename stem from the title alone, never the subtitle or
    /// the ASIN.
    pub(crate) fn stem(&self) -> String {
        super::super::clip_url::title_stem(&self.title)
    }
}

/// Why the ladder produced no metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AudiobookError {
    /// A series parent: only single books are references.
    Series { asin: String },
    /// A podcast parent or episode: bob files Audible books only.
    Podcast { asin: String },
    /// Neither tier yielded a real single-book title.
    NoMetadata { asin: String },
    /// An HTTP status that stopped the ladder.
    HttpStatus { asin: String, status: u16 },
    /// A transport failure (network, timeout, a refused redirect).
    Fetch { asin: String, error: FetchError },
}

impl AudiobookError {
    /// The text after `error:`.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Series { .. } => {
                "Audible series are not references".to_string()
            }
            Self::Podcast { .. } => {
                "Audible podcasts are not references".to_string()
            }
            Self::NoMetadata { asin } => {
                format!("Audible returned no book metadata for {asin}")
            }
            Self::HttpStatus { asin, status } => {
                format!("Audible answered HTTP {status} for book {asin}")
            }
            Self::Fetch { asin, error } => format!(
                "could not fetch Audible book {asin}: {}",
                error.message()
            ),
        }
    }

    /// The text after `hint:`, when there is one.
    pub(crate) fn hint(&self) -> Option<String> {
        match self {
            Self::Series { .. } => {
                Some("capture each book by its own link".to_string())
            }
            Self::Podcast { .. } => {
                Some("bob files Audible books only".to_string())
            }
            Self::NoMetadata { .. } => Some(
                "retry later; if it persists, Audible changed its page and bob needs an update"
                    .to_string(),
            ),
            Self::HttpStatus { .. } => Some("retry later".to_string()),
            Self::Fetch { error, .. } => error.hint().map(str::to_string),
        }
    }

    /// The `message\nhint: hint` body the error renderers expect.
    pub(crate) fn render(&self) -> String {
        match self.hint() {
            Some(hint) => format!("{}\nhint: {hint}", self.message()),
            None => self.message(),
        }
    }
}

/// Climb the metadata ladder for one book, downloading into `scratch`.
pub(crate) fn fetch_audiobook(
    code: &str,
    asin: &str,
    scratch: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Result<AudiobookMetadata, AudiobookError> {
    let asin = asin.to_ascii_uppercase();
    let (store_host, api_host) =
        super::hosts_for_code(code).ok_or_else(|| AudiobookError::Fetch {
            asin: asin.clone(),
            error: FetchError::new(format!(
                "unknown Audible marketplace: {code}"
            )),
        })?;
    let canonical = super::product_url(store_host, &asin);
    let mut ladder = Ladder::default();

    // Tier 1: the catalog API. Series and podcast products refuse;
    // stubs and failures fall down the ladder. Transient transport and
    // retryable HTTP failures are recorded so a double miss stays
    // retryable instead of becoming NoMetadata.
    let mut tier1_reason: Option<String> = None;
    let mut catalog_transient: Option<AudiobookError> = None;
    let mut page_transient: Option<AudiobookError> = None;
    let catalog = super::catalog_url(&api_host, &asin);
    match fetch_surface(
        &catalog,
        &scratch.join("audible-catalog.json"),
        JSON_MAX_BYTES,
        progress,
        &asin,
    ) {
        Ok(Surface::Body(body)) => {
            let product = parse_catalog_product(&body);
            check_delivery_type(product.as_ref(), &asin)?;
            if let Some(product) = product {
                if is_catalog_stub(&product) {
                    tier1_reason = Some("returned a stub".to_string());
                } else {
                    ladder
                        .absorb(catalog_fields(&product), FieldSource::Catalog);
                }
            } else {
                tier1_reason = Some("returned no product".to_string());
            }
        }
        Ok(Surface::Status(status)) => {
            tier1_reason = Some(format!("answered HTTP {status}"));
            catalog_transient = transient_http(&asin, status);
        }
        Err(error) => {
            tier1_reason = Some(describe_fetch(&error));
            catalog_transient = Some(error);
        }
    }

    // Tier 2: the product page JSON-LD, only when Tier 1 produced no
    // title.
    if ladder.fields.title.is_none() {
        let page = super::product_url(store_host, &asin);
        match fetch_surface(
            &page,
            &scratch.join("audible-product-page.html"),
            PAGE_MAX_BYTES,
            progress,
            &asin,
        ) {
            Ok(Surface::Body(body)) => {
                ladder.absorb(page_fields(&body), FieldSource::ProductPage);
            }
            Ok(Surface::Status(status)) => {
                tier1_reason.get_or_insert(format!("answered HTTP {status}"));
                page_transient = transient_http(&asin, status);
            }
            Err(error) => {
                tier1_reason.get_or_insert(describe_fetch(&error));
                page_transient = Some(error);
            }
        }
        if ladder.fields.title.is_none() {
            return Err(page_transient
                .or(catalog_transient)
                .unwrap_or(AudiobookError::NoMetadata { asin }));
        }
        let reason = tier1_reason.unwrap_or_else(|| "failed".to_string());
        ladder.warnings.push(format!(
            "audiobook metadata from the product page (catalog API {reason})"
        ));
    }

    Ok(ladder.finish(&asin, code, &canonical))
}

/// A retryable HTTP status from one ladder surface, or `None` for a
/// permanent miss such as 403/404.
fn transient_http(asin: &str, status: u16) -> Option<AudiobookError> {
    super::super::fetch::http_status_is_retryable(status).then(|| {
        AudiobookError::HttpStatus {
            asin: asin.to_string(),
            status,
        }
    })
}

/// What one ladder fetch produced.
enum Surface {
    /// A 200 body.
    Body(String),
    /// Any other HTTP status.
    Status(u16),
}

fn fetch_surface(
    url: &str,
    dest: &Path,
    max_bytes: u64,
    progress: Option<&dyn Fn(&str)>,
    asin: &str,
) -> Result<Surface, AudiobookError> {
    let fetched =
        fetch_url_capped(url, dest, FETCH_MAX_TIME_SECS, max_bytes, progress)
            .map_err(|error| AudiobookError::Fetch {
            asin: asin.to_string(),
            error,
        })?;
    if fetched.status != 200 {
        return Ok(Surface::Status(fetched.status));
    }
    Ok(read_lossy(&fetched.path)
        .map(Surface::Body)
        .unwrap_or(Surface::Status(fetched.status)))
}

fn read_lossy(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn describe_fetch(error: &AudiobookError) -> String {
    match error {
        AudiobookError::Fetch { error, .. } => error.message().to_string(),
        other => other.message(),
    }
}

/// Refuse series and podcast products before parsing anything else.
/// An absent type parses as a book and fails closed on its missing
/// title instead.
fn check_delivery_type(
    product: Option<&Value>,
    asin: &str,
) -> Result<(), AudiobookError> {
    let kind = product
        .and_then(|product| product.get("content_delivery_type"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if kind == "BookSeries" {
        return Err(AudiobookError::Series {
            asin: asin.to_string(),
        });
    }
    if kind == "PodcastParent" || kind == "PodcastEpisode" {
        return Err(AudiobookError::Podcast {
            asin: asin.to_string(),
        });
    }
    Ok(())
}

/// The parsed `product` object of a catalog response, or `None` when
/// the body is not JSON with a `product` object.
fn parse_catalog_product(body: &str) -> Option<Value> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    parsed.get("product").cloned()
}

/// Whether a catalog product is a stub: no title, or empty
/// `asset_details` with no product fields at all.
fn is_catalog_stub(product: &Value) -> bool {
    let title = product
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if !title.is_empty() {
        return false;
    }
    let assets_empty = product
        .get("asset_details")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    assets_empty && !catalog_has_fields(product)
}

/// Whether the product carries any parsed field besides its identity.
fn catalog_has_fields(product: &Value) -> bool {
    const FIELDS: &[&str] = &[
        "subtitle",
        "authors",
        "narrators",
        "publisher_name",
        "format_type",
        "runtime_length_min",
        "release_date",
        "publisher_summary",
        "product_images",
        "category_ladders",
    ];
    FIELDS.iter().any(|field| {
        product.get(field).is_some_and(|value| {
            !value.is_null()
                && value.as_str().is_none_or(|text| !text.trim().is_empty())
                && value.as_array().is_none_or(|items| !items.is_empty())
                && value.as_object().is_none_or(|map| !map.is_empty())
        })
    })
}

/// The fields one source yielded.
#[derive(Debug, Default, Clone, PartialEq)]
struct Fields {
    title: Option<String>,
    subtitle: Option<String>,
    authors: Vec<String>,
    narrators: Vec<String>,
    publisher: Option<String>,
    format_type: Option<String>,
    release_date: Option<NaiveDate>,
    duration_minutes: Option<u64>,
    language: Option<String>,
    cover_url: Option<String>,
    overview_html: Option<String>,
    series: Option<SeriesInfo>,
    genres: Vec<String>,
    rating: Option<Rating>,
}

/// Where each field came from.
#[derive(Debug, Default)]
struct Ladder {
    fields: Fields,
    sources: BTreeMap<AudiobookField, FieldSource>,
    warnings: Vec<String>,
}

impl Ladder {
    /// Fill each still-empty field from one tier, recording the tier.
    fn absorb(&mut self, tier: Fields, source: FieldSource) {
        let Self {
            fields, sources, ..
        } = self;
        let mut record = |field: AudiobookField, filled: bool| {
            if filled {
                sources.insert(field, source);
            }
        };
        record(AudiobookField::Title, take(&mut fields.title, tier.title));
        record(
            AudiobookField::Subtitle,
            take(&mut fields.subtitle, tier.subtitle),
        );
        let authors = tier.authors;
        let authors_filled = fields.authors.is_empty() && !authors.is_empty();
        if authors_filled {
            fields.authors = authors;
        }
        record(AudiobookField::Authors, authors_filled);
        let narrators = tier.narrators;
        let narrators_filled =
            fields.narrators.is_empty() && !narrators.is_empty();
        if narrators_filled {
            fields.narrators = narrators;
        }
        record(AudiobookField::Narrators, narrators_filled);
        record(
            AudiobookField::Publisher,
            take(&mut fields.publisher, tier.publisher),
        );
        record(
            AudiobookField::Format,
            take(&mut fields.format_type, tier.format_type),
        );
        record(
            AudiobookField::ReleaseDate,
            take(&mut fields.release_date, tier.release_date),
        );
        record(
            AudiobookField::Duration,
            take(&mut fields.duration_minutes, tier.duration_minutes),
        );
        record(
            AudiobookField::Language,
            take(&mut fields.language, tier.language),
        );
        record(
            AudiobookField::Cover,
            take(&mut fields.cover_url, tier.cover_url),
        );
        record(
            AudiobookField::Overview,
            take(&mut fields.overview_html, tier.overview_html),
        );
        record(
            AudiobookField::Series,
            take(&mut fields.series, tier.series),
        );
        let genres = tier.genres;
        let genres_filled = fields.genres.is_empty() && !genres.is_empty();
        if genres_filled {
            fields.genres = genres;
        }
        record(AudiobookField::Genres, genres_filled);
        record(
            AudiobookField::Rating,
            take(&mut fields.rating, tier.rating),
        );
    }

    fn finish(
        self,
        asin: &str,
        code: &str,
        canonical: &str,
    ) -> AudiobookMetadata {
        AudiobookMetadata {
            asin: asin.to_string(),
            code: code.to_string(),
            canonical_url: canonical.to_string(),
            title: self.fields.title.unwrap_or_default(),
            subtitle: self.fields.subtitle,
            authors: self.fields.authors,
            narrators: self.fields.narrators,
            publisher: self.fields.publisher,
            format_type: self
                .fields
                .format_type
                .map(|value| title_case_format(&value)),
            release_date: self.fields.release_date,
            duration_minutes: self.fields.duration_minutes,
            language: self.fields.language,
            cover_url: self.fields.cover_url,
            overview_html: self.fields.overview_html,
            series: self.fields.series,
            genres: self.fields.genres,
            rating: self.fields.rating,
            sources: self.sources,
            warnings: self.warnings,
        }
    }
}

/// Title-case a catalog format such as `unabridged` → `Unabridged`.
fn title_case_format(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => {
            first.to_uppercase().collect::<String>() + chars.as_str()
        }
        None => String::new(),
    }
}

fn take<T>(slot: &mut Option<T>, value: Option<T>) -> bool {
    if slot.is_none() && value.is_some() {
        *slot = value;
        true
    } else {
        false
    }
}

/// Parse the catalog API's `product` object into ladder fields.
fn catalog_fields(product: &Value) -> Fields {
    let mut fields = Fields::default();
    fields.title = person_text(product.get("title"));
    fields.subtitle = person_text(product.get("subtitle"));
    fields.authors = people(product.get("authors"));
    fields.narrators = people(product.get("narrators"));
    fields.publisher = person_text(product.get("publisher_name"));
    fields.format_type = person_text(product.get("format_type"));
    fields.release_date = release_date(product);
    fields.duration_minutes =
        product.get("runtime_length_min").and_then(Value::as_u64);
    fields.language = product
        .get("language")
        .and_then(Value::as_str)
        .and_then(map_language);
    fields.cover_url = catalog_cover(product);
    fields.overview_html = product
        .get("publisher_summary")
        .and_then(Value::as_str)
        .map(clean_overview)
        .filter(|html| !html.is_empty());
    fields.series = catalog_series(product);
    fields.genres = catalog_genres(product);
    fields.rating = catalog_rating(product);
    fields
}

/// A cleaned display string: invisibles stripped, whitespace
/// collapsed. `None` when nothing is left.
fn person_text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).and_then(clean_line)
}

/// The `name` of each entry of an `authors`/`narrators` array.
fn people(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.get("name")
                        .and_then(Value::as_str)
                        .and_then(clean_line)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The release date: `release_date` (`2021-08-10`), else `issue_date`.
fn release_date(product: &Value) -> Option<NaiveDate> {
    product
        .get("release_date")
        .or_else(|| product.get("issue_date"))
        .and_then(Value::as_str)
        .and_then(|text| {
            NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
        })
}

/// Prefer the 1024 px cover, then the 500 px one.
fn catalog_cover(product: &Value) -> Option<String> {
    let images = product.get("product_images")?;
    images
        .get("1024")
        .or_else(|| images.get("500"))
        .and_then(Value::as_str)
        .and_then(clean_line)
}

/// The series from a catalog `series` object, defensively: the name is
/// the first known name key, the sequence the first known sequence
/// key. `None` when no name survives.
fn catalog_series(product: &Value) -> Option<SeriesInfo> {
    let series = product.get("series")?;
    let object = series.as_object()?;
    const NAMES: &[&str] = &["title", "name", "series_title"];
    const SEQUENCES: &[&str] = &["sequence", "position", "volume", "number"];
    let name = NAMES.iter().find_map(|key| {
        object
            .get(*key)
            .and_then(Value::as_str)
            .and_then(clean_line)
    })?;
    let sequence = SEQUENCES.iter().find_map(|key| {
        object.get(*key).and_then(|value| {
            if let Some(text) = value.as_str() {
                clean_line(text)
            } else if value.is_number() {
                Some(value.to_string())
            } else {
                None
            }
        })
    });
    Some(SeriesInfo { name, sequence })
}

/// The leaf genre of each category ladder (at most 3), in ladder
/// order.
fn catalog_genres(product: &Value) -> Vec<String> {
    let mut genres = Vec::new();
    let Some(ladders) =
        product.get("category_ladders").and_then(Value::as_array)
    else {
        return genres;
    };
    for ladder in ladders {
        let Some(leaf) = ladder
            .get("ladder")
            .and_then(Value::as_array)
            .and_then(|steps| steps.last())
            .and_then(|step| step.get("name"))
            .and_then(Value::as_str)
            .and_then(clean_line)
        else {
            continue;
        };
        if genres
            .iter()
            .all(|known: &String| !known.eq_ignore_ascii_case(&leaf))
        {
            genres.push(leaf);
        }
        if genres.len() >= 3 {
            break;
        }
    }
    genres
}

/// The overall listener rating, or `None` when nobody rated the book.
fn catalog_rating(product: &Value) -> Option<Rating> {
    let overall = product.get("rating")?.get("overall_distribution")?;
    let count = overall.get("num_ratings").and_then(Value::as_u64)?;
    if count == 0 {
        return None;
    }
    let average = overall.get("average_rating").and_then(Value::as_f64)?;
    Some(Rating {
        average: (average * 10.0).round() / 10.0,
        count,
    })
}

/// Parse the product page's Schema.org `Audiobook` JSON-LD into ladder
/// fields. JSON-LD names no subtitle, series, or genres, so those stay
/// empty. Unknown shapes yield empty fields, never a panic.
fn page_fields(body: &str) -> Fields {
    let mut fields = Fields::default();
    let Some(book) = audiobook_json_ld(body) else {
        return fields;
    };
    fields.title = person_text(book.get("name"));
    fields.publisher = json_ld_party(book.get("publisher"));
    fields.release_date = book
        .get("datePublished")
        .and_then(Value::as_str)
        .and_then(|text| {
            NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
        });
    fields.duration_minutes = book
        .get("duration")
        .and_then(Value::as_str)
        .and_then(parse_iso8601_minutes);
    fields.language = book
        .get("inLanguage")
        .and_then(Value::as_str)
        .and_then(map_language);
    fields.cover_url = match book.get("image") {
        Some(Value::Array(images)) => {
            images.first().and_then(Value::as_str).and_then(clean_line)
        }
        other => person_text(other),
    };
    fields.overview_html = book
        .get("description")
        .and_then(Value::as_str)
        .map(clean_overview)
        .filter(|html| !html.is_empty());
    fields.authors = json_ld_people(book.get("author"));
    fields.narrators = json_ld_people(book.get("readBy"));
    fields.rating = json_ld_rating(book.get("aggregateRating"));
    fields
}

/// A `publisher` that is a bare string or a `{"name": …}` object.
fn json_ld_party(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Object(_)) => value
            .and_then(|object| object.get("name"))
            .and_then(Value::as_str)
            .and_then(clean_line),
        other => person_text(other),
    }
}

/// An `author`/`readBy` that is one object or an array of objects.
fn json_ld_people(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| {
                item.get("name")
                    .and_then(Value::as_str)
                    .and_then(clean_line)
            })
            .collect(),
        Some(Value::Object(_)) => value
            .and_then(|object| object.get("name"))
            .and_then(Value::as_str)
            .and_then(clean_line)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

/// An `aggregateRating` with a numeric or string value and count.
fn json_ld_rating(value: Option<&Value>) -> Option<Rating> {
    let rating = value?;
    let average = match rating.get("ratingValue") {
        Some(Value::Number(number)) => number.as_f64()?,
        Some(Value::String(text)) => text.trim().parse().ok()?,
        _ => return None,
    };
    let count = match rating.get("ratingCount") {
        Some(Value::Number(number)) => number.as_u64()?,
        Some(Value::String(text)) => text.trim().parse().ok()?,
        _ => return None,
    };
    if count == 0 {
        return None;
    }
    Some(Rating {
        average: (average * 10.0).round() / 10.0,
        count,
    })
}

/// The first Schema.org `Audiobook` object in the page's JSON-LD
/// blocks (an object or an array of objects per block).
fn audiobook_json_ld(body: &str) -> Option<Value> {
    let document = Html::parse_document(body);
    let selector = Selector::parse(r#"script[type="application/ld+json"]"#)
        .expect("static selector");
    for script in document.select(&selector) {
        let text: String = script.text().collect();
        let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let items: Vec<&Value> = match &parsed {
            Value::Array(items) => items.iter().collect(),
            Value::Object(_) => vec![&parsed],
            _ => continue,
        };
        for item in items {
            let is_book = item
                .get("@type")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.eq_ignore_ascii_case("Audiobook"));
            if is_book {
                return Some(item.clone());
            }
        }
    }
    None
}

/// Drop a leading paragraph whose letters are all uppercase (the
/// bestseller shout) and any review-quote or upsell block, keeping the
/// publisher's own overview. Returns cleaned paragraphs wrapped as
/// `<p>` HTML.
pub(crate) fn clean_overview(html: &str) -> String {
    // Split on paragraph and double-break boundaries, keeping each
    // block's inline markup out of the classification text.
    let blocks: Vec<String> =
        block_split().split(html).map(str::to_string).collect();
    let mut kept: Vec<String> = Vec::new();
    let mut leading = true;
    for block in blocks {
        let text = collapse_whitespace(&decode_entities(&strip_tags(&block)));
        if text.is_empty() {
            continue;
        }
        if leading && is_shout(&text) {
            continue;
        }
        leading = false;
        if is_review_block(&text) || is_upsell_block(&text) {
            continue;
        }
        kept.push(format!("<p>{}</p>", escape_html(&text)));
    }
    kept.join("\n")
}

fn block_split() -> &'static Regex {
    static SPLIT: OnceLock<Regex> = OnceLock::new();
    SPLIT.get_or_init(|| {
        Regex::new(
            r"(?i)</p\s*>|<p[^>]*>|<br[^>]*>\s*<br[^>]*>|</div\s*>|<div[^>]*>|</li\s*>|<li[^>]*>|</h\d\s*>|<h\d[^>]*>",
        )
        .expect("static regex")
    })
}

fn strip_tags(block: &str) -> String {
    tag_strip().replace_all(block, " ").into_owned()
}

fn tag_strip() -> &'static Regex {
    static STRIP: OnceLock<Regex> = OnceLock::new();
    STRIP.get_or_init(|| Regex::new(r"<[^>]*>").expect("static regex"))
}

/// Decode the entities publisher HTML actually uses, so review
/// quotes written as `&ldquo;…&rdquo; &mdash;Name` still read as
/// quotes with an attribution dash.
fn decode_entities(text: &str) -> String {
    const ENTITIES: &[(&str, &str)] = &[
        ("&ldquo;", "\u{201c}"),
        ("&rdquo;", "\u{201d}"),
        ("&lsquo;", "\u{2018}"),
        ("&rsquo;", "\u{2019}"),
        ("&mdash;", "\u{2014}"),
        ("&ndash;", "\u{2013}"),
        ("&hellip;", "\u{2026}"),
        ("&nbsp;", " "),
        ("&quot;", "\""),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&amp;", "&"),
    ];
    let mut decoded = text.to_string();
    for (entity, replacement) in ENTITIES {
        decoded = decoded.replace(entity, replacement);
    }
    decoded
}

fn collapse_whitespace(text: &str) -> String {
    strip_invisibles(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Uppercase shouting: at least two letters, and every letter
/// uppercase.
fn is_shout(text: &str) -> bool {
    let mut letters = 0;
    for c in text.chars() {
        if c.is_alphabetic() {
            letters += 1;
            if c.is_lowercase() {
                return false;
            }
        }
    }
    letters >= 2
}

/// A review block: a quoted passage with a dash attribution
/// (`"…." —Name`, `"…" - Name`).
fn is_review_block(text: &str) -> bool {
    review_quote().is_match(text)
}

fn review_quote() -> &'static Regex {
    static QUOTE: OnceLock<Regex> = OnceLock::new();
    QUOTE.get_or_init(|| {
        Regex::new(r#"["“”][^"“”]{8,}["“”]\s*[—–-]\s*\S"#)
            .expect("static regex")
    })
}

/// An upsell block: storefront trial banners, never publisher copy.
fn is_upsell_block(text: &str) -> bool {
    text.to_ascii_lowercase().contains("free trial")
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::super::test_support::FakeAudible;
    use super::*;

    const ASIN: &str = "1250834384";
    const CANONICAL: &str = "https://www.audible.com/pd/1250834384";

    fn catalog_url_for(asin: &str) -> String {
        super::super::catalog_url("api.audible.com", asin)
    }

    fn content_url_for(asin: &str) -> String {
        super::super::content_url("api.audible.com", asin)
    }

    fn page_url_for(asin: &str) -> String {
        super::super::product_url("audible.com", asin)
    }

    fn serve_catalog(fake: &FakeAudible, fixture: &str, status: u16) {
        fake.serve_url(
            &catalog_url_for(ASIN),
            status,
            "application/json",
            &std::fs::read(FakeAudible::fixture(fixture))
                .expect("read fixture"),
        );
    }

    #[test]
    fn catalog_tier_parses_every_field() {
        let fake = FakeAudible::new();
        serve_catalog(&fake, "catalog_four_thousand_weeks.json", 200);
        let scratch = fake.scratch("catalog");
        let metadata = fetch_audiobook("us", ASIN, &scratch, None)
            .expect("catalog parses");

        assert_eq!(metadata.asin, ASIN);
        assert_eq!(metadata.code, "us");
        assert_eq!(metadata.canonical_url, CANONICAL);
        assert_eq!(metadata.title, "Four Thousand Weeks");
        assert_eq!(
            metadata.subtitle.as_deref(),
            Some("Time Management for Mortals")
        );
        assert_eq!(metadata.authors, vec!["Oliver Burkeman".to_string()]);
        assert_eq!(metadata.narrators, vec!["Oliver Burkeman".to_string()]);
        assert_eq!(metadata.publisher.as_deref(), Some("Macmillan Audio"));
        assert_eq!(metadata.format_type.as_deref(), Some("Unabridged"));
        assert_eq!(
            metadata.release_date,
            Some(NaiveDate::from_ymd_opt(2021, 8, 10).expect("date"))
        );
        assert_eq!(metadata.duration_minutes, Some(373));
        assert_eq!(metadata.language.as_deref(), Some("en"));
        assert_eq!(
            metadata.cover_url.as_deref(),
            Some(
                "https://m.media-amazon.com/images/I/71VFAn+c5GL._SL1024_.jpg"
            )
        );
        assert_eq!(metadata.series, None);
        assert_eq!(
            metadata.genres,
            vec![
                "Philosophy".to_string(),
                "Personal Success".to_string(),
                "Time Management".to_string()
            ]
        );
        let rating = metadata.rating.clone().expect("rating parses");
        assert_eq!(rating.average, 4.7);
        assert!(rating.count > 6000);
        assert_eq!(metadata.author_line().as_deref(), Some("Oliver Burkeman"));
        assert_eq!(metadata.stem(), "four_thousand_weeks");
        // Every field came from the catalog; no fallback warning.
        assert!(metadata.warnings.is_empty());
        assert_eq!(
            metadata.source_of(AudiobookField::Title),
            Some(FieldSource::Catalog)
        );
        assert_eq!(
            metadata.source_of(AudiobookField::Cover),
            Some(FieldSource::Catalog)
        );
        // The shout never reaches the overview, but the book itself does.
        let overview = metadata.overview_html.expect("overview parses");
        assert!(!overview.contains("BESTSELLER"), "{overview}");
        assert!(!overview.contains("Vulture"), "{overview}");
        assert!(overview.contains("four thousand weeks"), "{overview}");
    }

    #[test]
    fn stub_falls_back_to_json_ld_with_one_warning() {
        let fake = FakeAudible::new();
        fake.serve_url(
            &catalog_url_for(ASIN),
            200,
            "application/json",
            &std::fs::read(FakeAudible::fixture("catalog_stub.json"))
                .expect("read stub"),
        );
        fake.serve_fixture(
            &page_url_for(ASIN),
            200,
            "text/html",
            &FakeAudible::fixture("product_page_four_thousand_weeks.html"),
        );
        let scratch = fake.scratch("stub");
        let metadata =
            fetch_audiobook("us", ASIN, &scratch, None).expect("falls back");

        assert_eq!(metadata.title, "Four Thousand Weeks");
        assert_eq!(metadata.authors, vec!["Oliver Burkeman".to_string()]);
        assert_eq!(metadata.duration_minutes, Some(373));
        assert_eq!(
            metadata.release_date,
            Some(NaiveDate::from_ymd_opt(2021, 8, 10).expect("date"))
        );
        assert_eq!(
            metadata.source_of(AudiobookField::Title),
            Some(FieldSource::ProductPage)
        );
        assert_eq!(metadata.warnings.len(), 1, "{:?}", metadata.warnings);
        assert!(
            metadata.warnings[0].contains("catalog API"),
            "{}",
            metadata.warnings[0]
        );
    }

    #[test]
    fn double_failure_fails_closed() {
        let fake = FakeAudible::new();
        fake.serve_url(
            &catalog_url_for(ASIN),
            200,
            "application/json",
            &std::fs::read(FakeAudible::fixture("catalog_stub.json"))
                .expect("read stub"),
        );
        fake.serve_url(&page_url_for(ASIN), 404, "text/html", b"missing");
        let scratch = fake.scratch("closed");
        assert_eq!(
            fetch_audiobook("us", ASIN, &scratch, None),
            Err(AudiobookError::NoMetadata {
                asin: ASIN.to_string()
            })
        );
    }

    #[test]
    fn double_retryable_status_stays_http_status() {
        let fake = FakeAudible::new();
        fake.serve_url(&catalog_url_for(ASIN), 503, "text/html", b"down");
        fake.serve_url(&page_url_for(ASIN), 503, "text/html", b"down");
        let scratch = fake.scratch("both-503");
        let error = fetch_audiobook("us", ASIN, &scratch, None)
            .expect_err("retryable status");
        assert_eq!(
            error,
            AudiobookError::HttpStatus {
                asin: ASIN.to_string(),
                status: 503,
            }
        );
        assert_eq!(error.hint().as_deref(), Some("retry later"));
    }

    #[test]
    fn catalog_transport_and_page_404_stays_fetch() {
        let fake = FakeAudible::new();
        fake.fail_url(&catalog_url_for(ASIN), 7);
        fake.serve_url(&page_url_for(ASIN), 404, "text/html", b"missing");
        let scratch = fake.scratch("catalog-transport");
        let error =
            fetch_audiobook("us", ASIN, &scratch, None).expect_err("transport");
        assert!(matches!(error, AudiobookError::Fetch { .. }), "{error:?}");
    }

    #[test]
    fn catalog_404_and_page_403_is_no_metadata() {
        let fake = FakeAudible::new();
        fake.serve_url(&catalog_url_for(ASIN), 404, "text/html", b"missing");
        fake.serve_url(&page_url_for(ASIN), 403, "text/html", b"denied");
        let scratch = fake.scratch("permanent-status");
        assert_eq!(
            fetch_audiobook("us", ASIN, &scratch, None),
            Err(AudiobookError::NoMetadata {
                asin: ASIN.to_string()
            })
        );
    }

    #[test]
    fn series_and_podcasts_refuse_with_hints() {
        let fake = FakeAudible::new();
        for (asin, fixture, message, hint) in [
            (
                "B012345678",
                "catalog_series.json",
                "Audible series are not references",
                "capture each book by its own link",
            ),
            (
                "B087654321",
                "catalog_podcast.json",
                "Audible podcasts are not references",
                "bob files Audible books only",
            ),
        ] {
            fake.serve_url(
                &catalog_url_for(asin),
                200,
                "application/json",
                &std::fs::read(FakeAudible::fixture(fixture))
                    .expect("read fixture"),
            );
            let scratch = fake.scratch(asin);
            let error = fetch_audiobook("us", asin, &scratch, None)
                .expect_err("refuses");
            assert_eq!(error.message(), message);
            assert_eq!(error.hint().as_deref(), Some(hint));
            assert!(error.render().contains("hint: "), "{}", error.render());
        }
    }

    #[test]
    fn shout_review_and_upsell_blocks_drop_from_overviews() {
        let html = "<p>AN INSTANT NEW YORK TIMES BESTSELLER</p>\
            <p>This program is read by the author.</p>\
            <p>&ldquo;Provocative and appealing.&rdquo; &mdash;Some Paper</p>\
            <p>Start your free trial today.</p>\
            <p>The average human lifespan is brief.</p>";
        let cleaned = clean_overview(html);
        assert!(!cleaned.contains("BESTSELLER"), "{cleaned}");
        assert!(!cleaned.contains("Provocative"), "{cleaned}");
        assert!(!cleaned.contains("free trial"), "{cleaned}");
        assert!(cleaned.contains("read by the author"), "{cleaned}");
        assert!(cleaned.contains("lifespan is brief"), "{cleaned}");
    }
}
