//! The book dossier builder shared by `bob ref create` and URL ingest.
//!
//! It turns the browserless Audible catalog and chapter responses into the
//! fixed `audiobook` adapter payload and a quiet, Bob-owned PDF.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};

use super::super::{
    audible::AudibleLink,
    clip_adapter::{
        AdapterFailure, ClipAdapterClient, RenderRequest, TablesSettings,
    },
    clip_url::title_stem,
    podcast::cover::CoverOutcome,
};
use super::{
    chapters::{self, AudioChapter, ChapterRole},
    fetch_audiobook_cover, hosts_for_code,
    metadata::{
        self, AudiobookError, AudiobookField, AudiobookMetadata, FieldSource,
    },
};

const WORKDIR_NAME: &str = "audiobook";
const ASSETS_DIR: &str = "assets";
pub(crate) const PAYLOAD_KIND: &str = "audiobook";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BookOverrides {
    pub(crate) title: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) published: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldOrigin {
    Override,
    Audible(FieldSource),
}

impl FieldOrigin {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Override => "override",
            Self::Audible(source) => source.label(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Dossier {
    pub(crate) metadata: AudiobookMetadata,
    pub(crate) chapters: Vec<AudioChapter>,
    pub(crate) cover: CoverOutcome,
    pub(crate) title: String,
    pub(crate) title_origin: FieldOrigin,
    pub(crate) author: Option<String>,
    pub(crate) author_origin: Option<FieldOrigin>,
    pub(crate) narrator: Option<String>,
    pub(crate) narrator_origin: Option<FieldOrigin>,
    pub(crate) published: Option<String>,
    pub(crate) published_origin: Option<FieldOrigin>,
    pub(crate) captured: String,
    pub(crate) warnings: Vec<String>,
    catalog_snapshot: Option<Value>,
    chapter_snapshot: Option<Value>,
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
    Metadata(AudiobookError),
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

/// Fetch the book facts, first-party chapter table, and cover into scratch.
pub(crate) fn prepare(
    book: &AudibleLink,
    overrides: &BookOverrides,
    captured: &str,
    scratch: &Path,
    chapters_setting: crate::native::config::AudibleChapters,
    progress: Option<&dyn Fn(&str)>,
) -> Result<Dossier, DossierError> {
    let AudibleLink::Book { code, asin, .. } = book else {
        return Err(DossierError::Metadata(AudiobookError::NoMetadata {
            asin: "unknown".to_string(),
        }));
    };
    let workdir = scratch.join(WORKDIR_NAME);
    fs::create_dir_all(&workdir).map_err(|error| DossierError::Io {
        message: format!("create {}: {error}", workdir.display()),
    })?;
    let metadata = metadata::fetch_audiobook(code, asin, &workdir, progress)
        .map_err(DossierError::Metadata)?;
    let (_, api_host) = hosts_for_code(code).expect("parsed marketplace");
    let (chapters, chapter_warning) = chapters::fetch_chapters(
        &api_host,
        asin,
        &workdir,
        chapters_setting,
        progress,
    );
    let cover = fetch_audiobook_cover(
        metadata.cover_url.as_deref(),
        &workdir.join(ASSETS_DIR),
        progress,
    );

    let title_origin = overrides.title.as_ref().map_or_else(
        || {
            FieldOrigin::Audible(
                metadata
                    .source_of(AudiobookField::Title)
                    .unwrap_or(FieldSource::Catalog),
            )
        },
        |_| FieldOrigin::Override,
    );
    let title = overrides
        .title
        .clone()
        .unwrap_or_else(|| metadata.title.clone());
    let author_origin = if overrides.author.is_some() {
        Some(FieldOrigin::Override)
    } else {
        metadata
            .source_of(AudiobookField::Authors)
            .map(FieldOrigin::Audible)
    };
    let author = overrides.author.clone().or_else(|| metadata.author_line());
    let narrator_origin = metadata
        .source_of(AudiobookField::Narrators)
        .map(FieldOrigin::Audible);
    let narrator = metadata.narrator_line();
    let (published, published_origin) =
        if let Some(value) = &overrides.published {
            (Some(value.clone()), Some(FieldOrigin::Override))
        } else {
            (
                metadata
                    .release_date
                    .map(|date| date.format("%Y-%m-%d").to_string()),
                metadata
                    .source_of(AudiobookField::ReleaseDate)
                    .map(FieldOrigin::Audible),
            )
        };

    let mut warnings = metadata.warnings.clone();
    if let Some(warning) = cover.warning() {
        warnings.push(warning.to_string());
    }
    if let Some(warning) = chapter_warning {
        warnings.push(warning);
    }
    let catalog_snapshot = read_json(&workdir.join("audible-catalog.json"));
    let chapter_snapshot = read_json(&workdir.join("audible-chapters.json"));

    Ok(Dossier {
        metadata,
        chapters,
        cover,
        title,
        title_origin,
        author,
        author_origin,
        narrator,
        narrator_origin,
        published,
        published_origin,
        captured: captured.to_string(),
        warnings,
        catalog_snapshot,
        chapter_snapshot,
        workdir,
    })
}

fn read_json(path: &Path) -> Option<Value> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

impl Dossier {
    pub(crate) fn canonical_url(&self) -> String {
        self.metadata.canonical_url.clone()
    }

    pub(crate) fn stem(&self) -> String {
        title_stem(&self.title)
    }

    pub(crate) fn pdf_author(&self) -> Option<String> {
        self.author.clone()
    }

    pub(crate) fn duration_display(&self) -> Option<String> {
        self.metadata
            .duration_minutes
            .map(super::format_duration_minutes)
    }

    pub(crate) fn chapter_count(&self) -> usize {
        self.chapters
            .iter()
            .filter(|chapter| chapter.role.is_story())
            .count()
    }

    pub(crate) fn muted_chapter_count(&self) -> usize {
        self.chapters
            .iter()
            .filter(|chapter| {
                matches!(chapter.role, ChapterRole::Front | ChapterRole::Back)
            })
            .count()
    }

    pub(crate) fn has_cover(&self) -> bool {
        self.cover.cover().is_some()
    }

    pub(crate) fn capture_summary(&self) -> String {
        let count = self.chapter_count();
        let chapters = match count {
            0 => "no chapters".to_string(),
            1 => "1 chapter".to_string(),
            count => format!("{count} chapters"),
        };
        format!("book dossier · {chapters}")
    }

    pub(crate) fn audible_snapshot(&self) -> Vec<u8> {
        let trim_catalog = self
            .catalog_snapshot
            .as_ref()
            .and_then(|raw| raw.get("product").cloned())
            .unwrap_or(Value::Null);
        let trim_chapters = self
            .chapter_snapshot
            .as_ref()
            .and_then(|raw| {
                raw.get("content_metadata")
                    .and_then(|metadata| metadata.get("chapter_info"))
                    .cloned()
            })
            .unwrap_or(Value::Null);
        serde_json::to_vec_pretty(&json!({
            "fetched_at": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            "catalog": trim_catalog,
            "chapters": trim_chapters,
        }))
        .unwrap_or_default()
    }

    pub(crate) fn article_json(&self) -> Value {
        let cover = self.cover.cover().and_then(|cover| {
            cover
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| format!("{ASSETS_DIR}/{name}"))
        });
        let chapters: Vec<Value> = self
            .chapters
            .iter()
            .map(|chapter| {
                json!({
                    "start_ms": chapter.start_ms,
                    "length_ms": chapter.length_ms,
                    "title": chapter.title,
                    "role": chapter.role.as_str(),
                })
            })
            .collect();
        let series = self.metadata.series.as_ref().map(|series| {
            json!({
                "name": series.name,
                "sequence": series.sequence,
            })
        });
        let rating = self.metadata.rating.as_ref().map(|rating| {
            json!({
                "average": rating.average,
                "count": rating.count,
            })
        });
        let provenance = self.provenance();
        let authors =
            if matches!(self.author_origin, Some(FieldOrigin::Override)) {
                self.author.iter().cloned().collect::<Vec<_>>()
            } else {
                self.metadata.authors.clone()
            };
        json!({
            "kind": PAYLOAD_KIND,
            "title": self.title,
            "source_url": self.canonical_url(),
            "captured": self.captured,
            "published": self.published,
            "language": self.metadata.language,
            "audiobook": {
                "subtitle": self.metadata.subtitle,
                "authors": authors,
                "narrators": self.metadata.narrators,
                "publisher": self.metadata.publisher,
                "format": self.metadata.format_type,
                "duration_minutes": self.metadata.duration_minutes,
                "series": series,
                "genres": self.metadata.genres,
                "rating": rating,
                "cover": cover,
                "access_url": self.canonical_url(),
                "overview_html": self.metadata.overview_html,
                "chapters": chapters,
                "asin": self.metadata.asin,
                "marketplace": self.metadata.code,
                "provenance": provenance,
            }
        })
    }

    fn provenance(&self) -> Vec<Value> {
        let metadata_source = self
            .metadata
            .source_of(AudiobookField::Title)
            .unwrap_or(FieldSource::Catalog);
        let mut sources = vec![json!({
            "label": "Metadata",
            "source": match metadata_source {
                FieldSource::Catalog => "Audible catalog API",
                FieldSource::ProductPage => "Audible product page JSON-LD",
            }
        })];
        if !self.chapters.is_empty() {
            sources.push(json!({ "label": "Chapters", "source": "Audible content metadata" }));
        }
        sources
    }

    pub(crate) fn render(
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
                message: format!("encode the audiobook payload: {error}"),
            },
        )?;
        fs::write(&article_json, payload)
            .map_err(|error| io("write", &article_json, error))?;
        let out_pdf = workdir.join("audiobook.pdf");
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
    use super::super::test_support::FakeAudible;
    use super::*;
    use crate::native::config::AudibleChapters;
    use crate::native::highlights_ref::audible::AudibleLink;

    const ASIN: &str = "1250834384";

    fn book() -> AudibleLink {
        AudibleLink::Book {
            code: "us",
            host: "audible.com",
            asin: ASIN.to_string(),
        }
    }

    fn serve_catalog(fake: &FakeAudible) {
        fake.serve_fixture(
            &super::super::catalog_url("api.audible.com", ASIN),
            200,
            "application/json",
            &FakeAudible::fixture("catalog_four_thousand_weeks.json"),
        );
    }

    #[test]
    fn article_json_uses_title_and_author_overrides() {
        let fake = FakeAudible::new();
        serve_catalog(&fake);
        let overrides = BookOverrides {
            title: Some("Custom Title".to_string()),
            author: Some("Jane Doe".to_string()),
            published: Some("2020-01-02".to_string()),
        };
        let dossier = prepare(
            &book(),
            &overrides,
            "2026-12-08",
            &fake.scratch("overrides"),
            AudibleChapters::Off,
            None,
        )
        .expect("dossier");
        let payload = dossier.article_json();
        assert_eq!(payload["title"], "Custom Title");
        assert_eq!(payload["audiobook"]["authors"], json!(["Jane Doe"]));
        assert_eq!(payload["published"], "2020-01-02");
        assert_eq!(
            payload["audiobook"]["narrators"],
            json!(["Oliver Burkeman"])
        );
    }
}
