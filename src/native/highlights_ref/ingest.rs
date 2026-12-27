//! Typed, non-printing URL ingest extracted from `bob ref create`.
//!
//! The background paths that clip a link — the capture worker and
//! `bob gkeep pull` — call [`ingest_url`]. It composes the same building
//! blocks as create (`resolve_url_syntactic`, `fetch_and_route`, `sources`
//! dedupe, `pdf_target` planning/stamp/install, `ClipAdapterClient`, the
//! podcast and audiobook dossier builders) with create's fixed
//! reading-queue defaults (blogs/papers/podcasts/books, status ready, no
//! force; companion audio only when `%l` asks, and never for Spotify
//! episodes or Audible books) plus the caller's
//! resolved parent route, holds the machine-wide ingest lock serializing
//! the capture worker and Keep pull, and installs with fsync. Web articles
//! and Spotify episodes also save create's write-once source store and
//! hand its pointer to intake. `bob ref create` keeps its own printing
//! routes and never calls [`ingest_url`]. Ingest writes nothing to stdout
//! and prints nothing to stderr itself; short status lines and warnings
//! go through [`IngestRequest::progress`] only.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::arxiv::ArxivPaper;
use super::clip_adapter::{
    CaptureRequest, ClipAdapterClient, MetadataOverrides,
};
use super::clip_url::{humanize_stem, stem_from_url, title_stem, WebUrl};
use super::io::vault_relative_path_value;
use super::listen::{ListenCommand, ListenError, ListenOutput, ListenValues};
use super::model::MarkerValue;
use super::model::{CommandError, Config};
use super::note::capture_clock;
use super::stamp::{
    compose_marker, plan_default_target, stamp_and_install,
    DefaultTargetIdentity, PdfInfo, TargetPlan,
};

/// Fixed reading-queue defaults for every ingest call.
const INGEST_STATUS: &str = "ready";
const INGEST_ARTICLE_REF_TYPE: &str = "blogs";
const INGEST_PDF_REF_TYPE: &str = "papers";
const INGEST_PODCAST_REF_TYPE: &str = "podcasts";
const INGEST_AUDIOBOOK_REF_TYPE: &str = "books";
const INGEST_VIDEO_REF_TYPE: &str = "videos";

/// One URL ingest request.
pub(crate) struct IngestRequest<'a> {
    /// Effective vault root; never from Clap.
    pub(crate) bob_dir: &'a Path,
    /// [`WebUrl::cleaned`] for the link (identity and fetch).
    pub(crate) url: &'a str,
    /// The URL as captured: the job's `url`, or Keep's `intent.original`.
    /// A Spotify episode's `?t=` becomes the dossier's Shared-at pill;
    /// identity still uses the canonical cleaned URL.
    pub(crate) original: &'a str,
    /// Resolved parent route stamped into the marker (e.g. `mac_inbox`).
    pub(crate) parent: &'a str,
    /// Whether `%l` requested companion audio.
    pub(crate) listen: bool,
    /// Commit-subject producer, `bob ref jobs run` or `bob gkeep pull`.
    pub(crate) producer: &'a str,
    /// Short status lines; never stdout.
    pub(crate) progress: Option<&'a dyn Fn(&str)>,
}

/// Which clip route produced the PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IngestRoute {
    Article,
    Pdf,
    Arxiv,
    Podcast,
    Audiobook,
    Video,
}

impl IngestRoute {
    /// The JSON spelling: `article`, `pdf`, `arxiv`, `podcast`,
    /// `audiobook`, or `video`.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Article => "article",
            Self::Pdf => "pdf",
            Self::Arxiv => "arxiv",
            Self::Podcast => "podcast",
            Self::Audiobook => "audiobook",
            Self::Video => "video",
        }
    }
}

/// Intake result attached to a newly clipped PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CreatedIntake {
    Ingested {
        note: String,
        reading_destination: Option<String>,
    },
    Queued {
        reason: String,
        detail: String,
    },
}

/// The outcome of [`ingest_url`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IngestOutcome {
    Created {
        /// Vault-relative final PDF (`lib/…` when ingested, else `xlib/…`).
        pdf: String,
        ref_type: String,
        title: Option<String>,
        route: IngestRoute,
        /// Vault-relative legacy note superseded by this capture, if any.
        superseded_legacy: Option<String>,
        intake: CreatedIntake,
    },
    AlreadyInLibrary {
        /// Vault-relative ref note that already records the link.
        note: String,
    },
    AlreadyQueued {
        /// Vault-relative intake PDF already queued for scan.
        pdf: String,
    },
}

/// Snake-case error kinds for [`IngestError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IngestErrorKind {
    Network,
    Timeout,
    HttpStatus,
    Browser,
    Dependency,
    Blocked,
    Thin,
    Render,
    UnsupportedContent,
    Collision,
    InvalidUrl,
    Internal,
    ListenConfig,
    ListenFailed,
    ListenNoAudio,
    ListenInterrupted,
}

impl IngestErrorKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            IngestErrorKind::Network => "network",
            IngestErrorKind::Timeout => "timeout",
            IngestErrorKind::HttpStatus => "http_status",
            IngestErrorKind::Browser => "browser",
            IngestErrorKind::Dependency => "dependency",
            IngestErrorKind::Blocked => "blocked",
            IngestErrorKind::Thin => "thin",
            IngestErrorKind::Render => "render",
            IngestErrorKind::UnsupportedContent => "unsupported_content",
            IngestErrorKind::Collision => "collision",
            IngestErrorKind::InvalidUrl => "invalid_url",
            IngestErrorKind::Internal => "internal",
            IngestErrorKind::ListenConfig => "listen_config",
            IngestErrorKind::ListenFailed => "listen_failed",
            IngestErrorKind::ListenNoAudio => "listen_no_audio",
            IngestErrorKind::ListenInterrupted => "listen_interrupted",
        }
    }

    /// Whether the caller should leave the link queued for another try.
    /// Narration failures are retryable: fixing the command and re-pulling
    /// succeeds without narrating twice.
    pub(crate) fn retryable_by_kind(self) -> bool {
        matches!(
            self,
            IngestErrorKind::Network
                | IngestErrorKind::Timeout
                | IngestErrorKind::Browser
                | IngestErrorKind::Dependency
                | IngestErrorKind::ListenConfig
                | IngestErrorKind::ListenFailed
                | IngestErrorKind::ListenNoAudio
                | IngestErrorKind::ListenInterrupted
        )
    }
}

/// A typed ingest failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IngestError {
    pub(crate) kind: IngestErrorKind,
    pub(crate) message: String,
    pub(crate) hint: Option<String>,
    /// Only `http_status` is conditionally retryable; `None` means the
    /// kind's default from [`IngestErrorKind::retryable_by_kind`].
    retryable_override: Option<bool>,
}

impl IngestError {
    pub(crate) fn retryable(&self) -> bool {
        self.retryable_override
            .unwrap_or_else(|| self.kind.retryable_by_kind())
    }

    /// A synthetic non-retryable failure, for worker recovery paths
    /// that fail without clipping (stale `running/` jobs at 2+
    /// attempts).
    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self {
            kind: IngestErrorKind::Internal,
            message: message.into(),
            hint: None,
            retryable_override: None,
        }
    }

    /// The shared fallback bullet used by capture and Keep when a clip
    /// fails: exactly `⚠️ Clip failed (<kind>): <message> · retry:
    /// bob ref create <quoted url> -P <parent>[ -L]`. The `-L` suffix is
    /// preserved when the original request asked for companion audio.
    pub(crate) fn fallback_note(
        &self,
        url: &str,
        parent: &str,
        listen: bool,
    ) -> String {
        fallback_note_for_with_listen(
            self.kind.as_str(),
            &self.message,
            url,
            parent,
            listen,
        )
    }
}

/// Render the shared fallback bullet from stored data, so the worker can
/// retry a `stuck/` fallback without the original [`IngestError`]. Identical
/// to [`IngestError::fallback_note`]. The listen-preserving form appends
/// ` -L` when the original request asked for companion audio.
pub(crate) fn fallback_note_for_with_listen(
    kind: &str,
    message: &str,
    url: &str,
    parent: &str,
    listen: bool,
) -> String {
    let collapsed = message
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let truncated = if collapsed.chars().count() > 120 {
        format!("{}…", collapsed.chars().take(120).collect::<String>())
    } else {
        collapsed
    };
    let escaped =
        crate::native::task_text_escape::escape_child_text(&truncated);
    let suffix = if listen { " -L" } else { "" };
    format!(
        "⚠️ Clip failed ({kind}): {escaped} · retry: bob ref create {} -P {parent}{suffix}",
        shell_quote_url(url),
    )
}

/// Map a [`ListenError`] to its deliberate [`IngestError`] without
/// substring matching on unrelated network messages.
fn listen_ingest_error(error: ListenError) -> IngestError {
    let (kind, message, hint) = match &error {
        ListenError::NotConfigured { message, hint }
        | ListenError::Invalid { message, hint } => {
            (IngestErrorKind::ListenConfig, message.clone(), hint.clone())
        }
        ListenError::Failed { message, hint } => {
            (IngestErrorKind::ListenFailed, message.clone(), hint.clone())
        }
        ListenError::NoAudio { message, hint } => (
            IngestErrorKind::ListenNoAudio,
            message.clone(),
            hint.clone(),
        ),
        ListenError::Interrupted { message, hint } => (
            IngestErrorKind::ListenInterrupted,
            message.clone(),
            hint.clone(),
        ),
    };
    IngestError {
        kind,
        message,
        hint: Some(hint),
        retryable_override: Some(true),
    }
}

/// Resolve and validate the configured listen command before any
/// fetch/render, while the ingest lock is held. A missing or invalid
/// command fails fast without touching the network or vault.
fn require_listen_command() -> Result<ListenCommand, IngestError> {
    super::listen::require_validated().map_err(listen_ingest_error)
}

/// Run narration quietly (never stdout) and map its typed failure.
fn run_listen_quiet(
    command: &ListenCommand,
    values: &ListenValues,
) -> Result<std::path::PathBuf, IngestError> {
    super::listen::run_listen_with_output(command, values, ListenOutput::Quiet)
        .map_err(listen_ingest_error)
}

/// Shell-quote a cleaned URL: bare when it matches
/// `^[A-Za-z0-9._~:/%+=-]+$`, else single-quoted with `'\''` for `'`.
fn shell_quote_url(url: &str) -> String {
    let bare = !url.is_empty()
        && url.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'.' | b'_'
                        | b'~'
                        | b':'
                        | b'/'
                        | b'%'
                        | b'+'
                        | b'='
                        | b'-'
                )
        });
    if bare {
        url.to_string()
    } else {
        format!("'{}'", url.replace('\'', "'\\''"))
    }
}

/// Classify an error message into its [`IngestErrorKind`], preserving the
/// adapter's `kind: msg` prefix when present.
fn classify_message(message: &str) -> IngestErrorKind {
    if let Some((kind, _)) = message.split_once(": ") {
        match kind {
            "network" => return IngestErrorKind::Network,
            "timeout" => return IngestErrorKind::Timeout,
            "browser" => return IngestErrorKind::Browser,
            "blocked" => return IngestErrorKind::Blocked,
            "thin" => return IngestErrorKind::Thin,
            "render" => return IngestErrorKind::Render,
            _ => {}
        }
    }
    classify_unprefixed(message)
}

fn classify_unprefixed(message: &str) -> IngestErrorKind {
    if message.contains("invalid URL")
        || message.contains("unsupported URL scheme")
        || message.contains("URLs with userinfo")
        || message.contains("URL has no host")
        || message.contains("is_private")
        || message.contains("private address")
        || message.contains("not a global")
    {
        return IngestErrorKind::InvalidUrl;
    }
    if message.contains("cannot resolve host")
        || message.contains("connection failed")
        || message.contains("TLS failure")
        || message.contains("navigation failed")
        || message.contains("could not download the PDF")
        || message.contains("curl failed (exit")
    {
        return IngestErrorKind::Network;
    }
    if message.contains("timed out") {
        return IngestErrorKind::Timeout;
    }
    if message.contains("curl command not found")
        || message.contains("uv was not found")
        || message.contains("web clip adapter is not installed")
        || message.contains("start the web clip adapter")
        || message.contains("install curl")
    {
        return IngestErrorKind::Dependency;
    }
    if message.contains("server returned HTTP") {
        return IngestErrorKind::HttpStatus;
    }
    if message.contains("unsupported content type")
        || message.contains("server said PDF but sent something else")
        || message.contains("larger than 95 MiB")
        || message.contains("PDF larger than")
        || message.contains("PDF is encrypted")
        || message.contains("PDF has no pages")
        || message.contains("is not an article")
        || message.contains("article extraction")
    {
        return IngestErrorKind::UnsupportedContent;
    }
    if message.contains("refusing to create")
        || message.contains("already carries a Highlights marker")
        || message.contains("already captured")
        || message.contains("already queued")
        || message.contains("sidecar") && message.contains("already exists")
    {
        return IngestErrorKind::Collision;
    }
    if message.contains("the web clip adapter crashed")
        || message.contains("terminated by a signal")
        || message.contains("invalid JSON")
        || message.contains("spoke protocol")
    {
        return IngestErrorKind::Internal;
    }
    IngestErrorKind::Internal
}

/// Only 408, 429, and 5xx HTTP statuses are retryable.
fn http_status_retryable(message: &str) -> bool {
    let Some(code) = message
        .split("HTTP")
        .nth(1)
        .and_then(|tail| {
            tail.split(|c: char| !c.is_ascii_digit())
                .find(|part| !part.is_empty())
        })
        .and_then(|digits| digits.parse::<u16>().ok())
    else {
        return false;
    };
    super::fetch::http_status_is_retryable(code)
}

fn ingest_error(message: String, hint: Option<String>) -> IngestError {
    let kind = classify_message(&message);
    let retryable_override = match kind {
        IngestErrorKind::HttpStatus => Some(http_status_retryable(&message)),
        _ => None,
    };
    IngestError {
        kind,
        message,
        hint,
        retryable_override,
    }
}

fn command_error(error: CommandError) -> IngestError {
    let (message, hint) = split_hint(&error.message);
    ingest_error(message, hint)
}

fn split_hint(message: &str) -> (String, Option<String>) {
    match message.split_once("\nhint: ") {
        Some((first, hint)) => (first.to_string(), Some(hint.to_string())),
        None => (message.to_string(), None),
    }
}

/// Recovery hint for a post-listen install failure: rebind the kept
/// episode explicitly.
fn bind_ingest_hint(cleaned_url: &str, scratch_audio: &Path) -> String {
    format!(
        "bind it with bob ref create {} --audio {}",
        shell_quote_url(cleaned_url),
        scratch_audio.display()
    )
}

/// Stamp the PDF into scratch *before* narration, run the listen quietly
/// (never stdout), recheck collisions, install audio then PDF, and clean
/// up only audio created by this attempt if PDF installation fails. Paid
/// audio is retained with the recovery hint on post-listen errors. Shares
/// guarantees with create; never installs a PDF first and then narrates.
#[allow(clippy::too_many_arguments)]
fn stamp_listen_and_install_for_ingest(
    scratch: &mut super::workdir::ScratchDir,
    target_plan: &TargetPlan,
    command: &ListenCommand,
    listen_target: &str,
    listen_pdf: &Path,
    listen_title: &str,
    cleaned_url: &str,
    stamp_source: &Path,
    marker: &str,
    info: &PdfInfo,
    progress: Option<&dyn Fn(&str)>,
) -> Result<usize, IngestError> {
    // Fail fast before the paid render: no audio exists yet.
    let (stamped, page_count) = super::pdf_target::stamp_pdf_to_scratch(
        stamp_source,
        scratch,
        marker,
        info,
    )
    .map_err(command_error)?;
    let flow = super::listen::plan_listen_flow(
        target_plan,
        scratch,
        &target_plan.stem,
    )
    .map_err(command_error)?;
    let values = ListenValues {
        target: listen_target.to_string(),
        pdf: listen_pdf.to_path_buf(),
        audio: flow.scratch_audio.clone(),
        title: listen_title.to_string(),
    };
    run_listen_quiet(command, &values)?;
    // The vault may have changed during a long listen: recheck
    // target/audio collisions after narration.
    if let Err(error) = super::stamp::refuse_target_collisions(
        &target_plan.target,
        &target_plan.sidecar,
        &target_plan.workflow,
        false,
    ) {
        let cmd = command_error(error);
        let hint = bind_ingest_hint(cleaned_url, &flow.scratch_audio);
        let kept = super::listen::post_listen_error_quiet(
            scratch,
            &flow.scratch_audio,
            cmd.message.clone(),
            hint,
            progress,
        );
        let (message, hint) = split_hint(&kept.message);
        return Err(IngestError {
            kind: IngestErrorKind::Collision,
            message,
            hint,
            retryable_override: Some(false),
        });
    }
    // The episode installs with the staged PDF inside the granted
    // boundary, so a hold keeps the scratch audio with its rebind hint
    // and publishes neither.
    let session = super::marker_write::MarkerWriteSession::for_explicit_write()
        .map_err(|error| {
            let cmd = command_error(error);
            let hint = bind_ingest_hint(cleaned_url, &flow.scratch_audio);
            let kept = super::listen::post_listen_error_quiet(
                scratch,
                &flow.scratch_audio,
                cmd.message.clone(),
                hint,
                progress,
            );
            let (message, hint) = split_hint(&kept.message);
            IngestError {
                kind: IngestErrorKind::Collision,
                message,
                hint,
                retryable_override: Some(false),
            }
        })?;
    match super::publish::install_staged_pdf_with_listen(
        &session,
        &stamped,
        &target_plan.target,
        None,
        &flow,
        false,
        page_count,
    ) {
        Ok(_) => Ok(page_count),
        Err(error) => {
            let cmd = command_error(error);
            let hint = bind_ingest_hint(cleaned_url, &flow.scratch_audio);
            let kept = super::listen::post_listen_error_quiet(
                scratch,
                &flow.scratch_audio,
                cmd.message.clone(),
                hint,
                progress,
            );
            let (message, hint) = split_hint(&kept.message);
            // Audio and PDF install collisions are non-retryable without
            // --force, like the non-listen collision path.
            Err(IngestError {
                kind: IngestErrorKind::Collision,
                message,
                hint,
                retryable_override: Some(false),
            })
        }
    }
}

/// Machine-wide ingest lock: `bob_cli_state_dir()/ref/ingest.lock` (fs2
/// exclusive, blocking). Reports `waiting for another clip…` once through
/// `progress` while it waits.
fn lock_ingest(
    progress: Option<&dyn Fn(&str)>,
) -> Result<fs::File, IngestError> {
    lock_ingest_at(
        &crate::native::env::bob_cli_state_dir().join("ref"),
        progress,
    )
}

fn lock_ingest_at(
    dir: &Path,
    progress: Option<&dyn Fn(&str)>,
) -> Result<fs::File, IngestError> {
    let path = dir.join("ingest.lock");
    let file = crate::native::env::create_state_lock_file(dir, "ingest.lock")
        .map_err(|error| {
        ingest_error(
            format!("open ingest lock {}: {error}", path.display()),
            None,
        )
    })?;
    {
        use fs2::FileExt;
        if file.try_lock_exclusive().is_err() {
            if let Some(report) = progress {
                report("waiting for another clip…");
            }
            file.lock_exclusive().map_err(|error| {
                ingest_error(
                    format!("take ingest lock {}: {error}", path.display()),
                    None,
                )
            })?;
        }
        Ok(file)
    }
}

/// Clip one URL into the reading queue without printing anything.
///
/// Fixed defaults: route-default ref type, status `ready`, no force, no
/// title or name override. The marker parent is the request's resolved
/// parent route. When `request.listen` is true, companion audio is
/// narrated with the configured listen command using the same cleaned
/// URL, resolved title, unstamped PDF, and scratch audio placeholder
/// meanings as CLI create. Spotify episodes ignore `listen` so a job
/// queued with `%l` before this route still files. Audible books ignore
/// `listen` the same way: the marker is a hint, never narration.
pub(crate) fn ingest_url(
    request: &IngestRequest,
) -> Result<IngestOutcome, IngestError> {
    ingest_url_with_youtube_oembed(request, None)
}

/// [`ingest_url`] with an optional pre-fetched YouTube `oEmbed` payload
/// so Google Keep titled-video verification never double-fetches tier 1.
pub(crate) fn ingest_url_with_youtube_oembed(
    request: &IngestRequest,
    prefetched_oembed: Option<&super::youtube::metadata::OembedFloor>,
) -> Result<IngestOutcome, IngestError> {
    let keep_reason = match super::intake::ingest_on_create() {
        Ok((true, _)) => None,
        Ok((false, why)) => Some(why),
        Err(error) => return Err(ingest_error(error.to_string(), None)),
    };
    let config = Config::for_vault(request.bob_dir);
    let spotify_url = spotify_ingest_url(request)?;
    let (url, arxiv) = super::target::resolve_url_syntactic(
        spotify_url.as_deref().unwrap_or(request.url),
    )
    .map_err(command_error)?;
    let episode = spotify_episode_for_ingest(request, spotify_url.as_deref());
    let audiobook = audible_book_for_ingest(request)?;
    let video = youtube_video_for_ingest(request)?;
    let dedupe_key = match (&episode, &arxiv, &audiobook, &video) {
        (Some(episode), _, _, _) => episode.dedupe_key(),
        (None, _, Some(book), _) => book.canonical_url().expect("book link"),
        (None, _, _, Some(video)) => {
            format!("https://www.youtube.com/watch?v={}", video.id)
        }
        (None, Some(paper), _, _) => paper.dedupe_key(),
        (None, None, None, None) => url.dedupe_key.clone(),
    };
    // Pre-lock dedupe so already-known links never take the lock.
    // Existing references stay fast unchanged outcomes even when marked:
    // the shorthand never adds audio to them.
    let recorded = super::sources::collect_recorded_source_urls(&config)
        .map_err(|error| {
            ingest_error(error.message.clone(), error.hint.clone())
        })?;
    if let Some(outcome) =
        outcome_for_refusing_hit(&config, &recorded, &dedupe_key, None)
    {
        return Ok(outcome);
    }
    let legacy = super::sources::legacy_hits(&recorded, &dedupe_key);
    let superseded_legacy = legacy
        .first()
        .map(|hit| vault_relative_path_value(&config, &hit.path));

    let _lock = lock_ingest(request.progress)?;
    // Re-check under the lock: another worker may have queued the link
    // while this call waited.
    let recorded = super::sources::collect_recorded_source_urls(&config)
        .map_err(|error| {
            ingest_error(error.message.clone(), error.hint.clone())
        })?;
    if let Some(outcome) =
        outcome_for_refusing_hit(&config, &recorded, &dedupe_key, None)
    {
        return Ok(outcome);
    }
    // For a new marked import, resolve/validate the listen command
    // before fetch/render, while retaining the ingest lock and its
    // under-lock dedupe recheck. Spotify episodes, Audible books, and
    // YouTube videos skip this: `%l` is a hint, not narration.
    let listen_command = if request.listen
        && episode.is_none()
        && audiobook.is_none()
        && video.is_none()
    {
        Some(require_listen_command()?)
    } else {
        None
    };

    // Web articles, Spotify episodes, Audible books, and YouTube videos
    // save a source store; its verified pointer rides intake the way
    // create's does.
    let (outcome, source_pointer) = if let Some(episode) = episode {
        ingest_podcast_route(
            &config,
            episode,
            &url,
            &recorded,
            superseded_legacy,
            request.parent,
            request.progress,
        )?
    } else if let Some(book) = audiobook {
        ingest_audiobook_route(
            &config,
            book,
            &url,
            &recorded,
            superseded_legacy,
            request.parent,
            request.progress,
        )?
    } else if let Some(video) = video {
        ingest_video_route(
            &config,
            video,
            &url,
            &recorded,
            superseded_legacy,
            request.parent,
            request.progress,
            prefetched_oembed,
        )?
    } else if let Some(paper) = arxiv {
        let outcome = ingest_arxiv_route(
            &config,
            &paper,
            &url,
            &recorded,
            superseded_legacy,
            request.parent,
            request.progress,
            listen_command.as_ref(),
        )?;
        (outcome, None)
    } else {
        let mut scratch = super::workdir::ScratchDir::create("ingest")
            .map_err(command_error)?;
        // Ingest stays silent: the TTY `fetching …` line is dropped (None).
        match super::target::fetch_and_route(url.clone(), &scratch, None)
            .map_err(command_error)?
        {
            super::target::CreateSource::PdfUrl {
                url, downloaded, ..
            } => {
                let outcome = ingest_pdf_url_route(
                    &config,
                    &url,
                    &downloaded,
                    &mut scratch,
                    &recorded,
                    superseded_legacy,
                    request.parent,
                    request.progress,
                    listen_command.as_ref(),
                )?;
                (outcome, None)
            }
            super::target::CreateSource::WebArticle { url } => {
                ingest_article_route(
                    &config,
                    &url,
                    &recorded,
                    superseded_legacy,
                    request.parent,
                    request.progress,
                    listen_command.as_ref(),
                )?
            }
            _ => {
                return Err(ingest_error(
                    "unexpected target classification".to_string(),
                    None,
                ));
            }
        }
    };
    apply_intake(
        request,
        &config,
        outcome,
        keep_reason,
        source_pointer.as_deref(),
    )
}

/// The URL a Spotify request ingests, resolved before both dedupe
/// probes: a short link becomes the final URL it redirects to, and
/// `None` keeps `request.url`. A link that names anything but one episode
/// fails as a typed, permanent `unsupported_content` error carrying the
/// create refusal's message and hint; a short-link fetch failure keeps
/// its classified (often retryable) kind.
fn spotify_ingest_url(
    request: &IngestRequest,
) -> Result<Option<String>, IngestError> {
    use super::spotify::{resolve_short_link, ShortLinkError, SpotifyLink};
    let unsupported = |refusal: super::spotify::SpotifyRefusal| IngestError {
        kind: IngestErrorKind::UnsupportedContent,
        message: refusal.message,
        hint: Some(refusal.hint.to_string()),
        retryable_override: Some(false),
    };
    let Some(link) = SpotifyLink::parse(request.url) else {
        return Ok(None);
    };
    if let Some(refusal) = link.refusal(request.url.trim()) {
        return Err(unsupported(refusal));
    }
    let SpotifyLink::Short { url } = &link else {
        return Ok(None);
    };
    let scratch = super::workdir::ScratchDir::create("ingest-spotify-link")
        .map_err(command_error)?;
    match resolve_short_link(url, scratch.path(), None) {
        Ok(resolved) => {
            let named = resolved
                .link
                .canonical_url()
                .unwrap_or_else(|| resolved.final_url.clone());
            match resolved.link.refusal(&named) {
                Some(refusal) => Err(unsupported(refusal)),
                None => Ok(Some(resolved.final_url)),
            }
        }
        Err(ShortLinkError::NotEntity(refusal)) => Err(unsupported(refusal)),
        Err(ShortLinkError::Fetch(error)) => Err(ingest_error(
            error.message().to_string(),
            error.hint().map(str::to_string),
        )),
    }
}

/// The episode this ingest names, if it names one. `?t=` is taken from
/// the original URL first (the job's `url` / Keep's `intent.original`),
/// then from a resolved short link, then from the cleaned URL.
fn spotify_episode_for_ingest(
    request: &IngestRequest,
    resolved: Option<&str>,
) -> Option<super::spotify::SpotifyEpisode> {
    use super::spotify::SpotifyLink;
    let from =
        |raw: &str| SpotifyLink::parse(raw).and_then(|link| link.episode());
    from(request.original)
        .or_else(|| resolved.and_then(from))
        .or_else(|| from(request.url))
}

/// The Audible book this ingest names, if it names one. Anything else
/// on an Audible or Amazon host fails as a typed, permanent
/// `unsupported_content` error carrying the create refusal's message and
/// hint.
fn audible_book_for_ingest(
    request: &IngestRequest,
) -> Result<Option<super::audible::AudibleLink>, IngestError> {
    use super::audible::AudibleLink;
    let unsupported = |refusal: super::audible::AudibleRefusal| IngestError {
        kind: IngestErrorKind::UnsupportedContent,
        message: refusal.message,
        hint: Some(refusal.hint.to_string()),
        retryable_override: Some(false),
    };
    let Some(link) = AudibleLink::parse(request.url) else {
        return Ok(None);
    };
    if let Some(refusal) = link.refusal(request.url.trim()) {
        return Err(unsupported(refusal));
    }
    match link {
        book @ AudibleLink::Book { .. } => Ok(Some(book)),
        _ => Ok(None),
    }
}

/// The YouTube video this ingest names, if it names one. Anything else
/// on a YouTube host fails as a typed, permanent `unsupported_content`
/// error carrying the refusal message and hint.
fn youtube_video_for_ingest(
    request: &IngestRequest,
) -> Result<Option<super::youtube::YouTubeVideo>, IngestError> {
    use super::youtube::YouTubeLink;
    let Some(link) = YouTubeLink::parse(request.url) else {
        return Ok(None);
    };
    if let Some(refusal) = link.refusal() {
        return Err(IngestError {
            kind: IngestErrorKind::UnsupportedContent,
            message: refusal.message.clone(),
            hint: Some(refusal.hint.to_string()),
            retryable_override: Some(false),
        });
    }
    let from_original = YouTubeLink::parse(request.original)
        .and_then(|parsed| parsed.video().cloned());
    Ok(from_original.or_else(|| link.video().cloned()))
}

/// Map a dossier failure to a typed ingest error without going through
/// the substring classifier: HTTP statuses, transport, missing title,
/// and adapter render/browser failures keep the kinds the plan names.
fn dossier_ingest_error(
    error: super::podcast::dossier::DossierError,
) -> IngestError {
    use super::podcast::dossier::DossierError;
    use super::podcast::metadata::EpisodeError;
    match error {
        DossierError::Episode(error) => match error {
            EpisodeError::NotFound { .. } => IngestError {
                kind: IngestErrorKind::HttpStatus,
                message: error.message(),
                hint: error.hint(),
                retryable_override: Some(false),
            },
            EpisodeError::HttpStatus { .. } => IngestError {
                kind: IngestErrorKind::HttpStatus,
                message: error.message(),
                hint: error.hint(),
                retryable_override: Some(error.retryable()),
            },
            EpisodeError::Fetch {
                error: ref fetch, ..
            } => {
                let kind = if fetch.message().starts_with("timed out") {
                    IngestErrorKind::Timeout
                } else {
                    IngestErrorKind::Network
                };
                IngestError {
                    kind,
                    message: error.message(),
                    hint: error.hint(),
                    retryable_override: None,
                }
            }
            EpisodeError::NoMetadata { .. } => IngestError {
                kind: IngestErrorKind::Thin,
                message: error.message(),
                hint: error.hint(),
                retryable_override: Some(false),
            },
        },
        DossierError::Render { message, hint } => {
            let kind = if message.starts_with("browser:") {
                IngestErrorKind::Browser
            } else {
                IngestErrorKind::Render
            };
            IngestError {
                kind,
                message,
                hint,
                retryable_override: None,
            }
        }
        DossierError::Io { message } => IngestError {
            kind: IngestErrorKind::Internal,
            message,
            hint: None,
            retryable_override: None,
        },
    }
}

/// Map an audiobook dossier failure to a typed ingest error without
/// going through the substring classifier. Series, podcast, and no-title
/// results are permanent `unsupported_content` errors carrying the
/// create message and hint; transient failures keep their classified
/// (retryable) kinds, so a failed fetch falls back to the existing inbox
/// task instead of a storefront PDF.
fn audiobook_ingest_error(
    error: super::audiobook::dossier::DossierError,
) -> IngestError {
    use super::audiobook::dossier::DossierError;
    use super::audiobook::metadata::AudiobookError;
    match error {
        DossierError::Metadata(error) => match error {
            AudiobookError::Series { .. }
            | AudiobookError::Podcast { .. }
            | AudiobookError::NoMetadata { .. } => IngestError {
                kind: IngestErrorKind::UnsupportedContent,
                message: error.message(),
                hint: error.hint(),
                retryable_override: Some(false),
            },
            AudiobookError::HttpStatus { status, .. } => IngestError {
                kind: IngestErrorKind::HttpStatus,
                message: error.message(),
                hint: error.hint(),
                retryable_override: Some(
                    super::fetch::http_status_is_retryable(status),
                ),
            },
            AudiobookError::Fetch {
                error: ref fetch, ..
            } => {
                let kind = if fetch.message().starts_with("timed out") {
                    IngestErrorKind::Timeout
                } else {
                    IngestErrorKind::Network
                };
                IngestError {
                    kind,
                    message: error.message(),
                    hint: error.hint(),
                    retryable_override: None,
                }
            }
        },
        DossierError::Render { message, hint } => {
            let kind = if message.starts_with("browser:") {
                IngestErrorKind::Browser
            } else {
                IngestErrorKind::Render
            };
            IngestError {
                kind,
                message,
                hint,
                retryable_override: None,
            }
        }
        DossierError::Io { message } => IngestError {
            kind: IngestErrorKind::Internal,
            message,
            hint: None,
            retryable_override: None,
        },
    }
}

/// Map a YouTube metadata error to a typed ingest error without going
/// through the substring classifier.
pub(crate) fn youtube_metadata_ingest_error(
    error: super::youtube::metadata::YoutubeError,
) -> IngestError {
    use super::youtube::metadata::YoutubeError;
    match error {
        YoutubeError::UnsupportedContent { .. } => {
            let rendered = error.render();
            let (message, hint) = match rendered.split_once("\nhint: ") {
                Some((msg, hint)) => (msg.to_string(), Some(hint.to_string())),
                None => (rendered, None),
            };
            IngestError {
                kind: IngestErrorKind::UnsupportedContent,
                message,
                hint,
                retryable_override: Some(false),
            }
        }
        YoutubeError::HttpStatus { status, .. } => {
            let rendered = error.render();
            let (message, hint) = match rendered.split_once("\nhint: ") {
                Some((msg, hint)) => (msg.to_string(), Some(hint.to_string())),
                None => (rendered, None),
            };
            IngestError {
                kind: IngestErrorKind::HttpStatus,
                message,
                hint,
                retryable_override: Some(
                    super::fetch::http_status_is_retryable(status),
                ),
            }
        }
        YoutubeError::Fetch { ref message, .. } => {
            let kind = if message.starts_with("timed out") {
                IngestErrorKind::Timeout
            } else {
                IngestErrorKind::Network
            };
            let rendered = error.render();
            IngestError {
                kind,
                message: rendered,
                hint: None,
                retryable_override: None,
            }
        }
    }
}

/// Map a YouTube dossier failure to a typed ingest error without going
/// through the substring classifier.
fn youtube_ingest_error(
    error: super::youtube::dossier::DossierError,
) -> IngestError {
    use super::youtube::dossier::DossierError;
    match error {
        DossierError::Metadata(error) => youtube_metadata_ingest_error(error),
        DossierError::Render { message, hint } => {
            let kind = if message.starts_with("browser:") {
                IngestErrorKind::Browser
            } else {
                IngestErrorKind::Render
            };
            IngestError {
                kind,
                message,
                hint,
                retryable_override: None,
            }
        }
        DossierError::Io { message } => IngestError {
            kind: IngestErrorKind::Internal,
            message,
            hint: None,
            retryable_override: None,
        },
    }
}

/// File a Spotify episode through the shared dossier builder.
#[allow(clippy::too_many_arguments)]
fn ingest_podcast_route(
    config: &Config,
    episode: super::spotify::SpotifyEpisode,
    url: &WebUrl,
    recorded: &[super::sources::RecordedSource],
    superseded_legacy: Option<String>,
    parent: &str,
    progress: Option<&dyn Fn(&str)>,
) -> Result<(IngestOutcome, Option<String>), IngestError> {
    use super::podcast::dossier::{self, EpisodeOverrides};
    let (table_layout, table_prose_words) =
        super::create::table_layout_settings().map_err(command_error)?;
    let tables = super::clip_adapter::TablesSettings {
        layout: table_layout,
        prose_words: table_prose_words,
    };
    let clock = capture_clock();
    let scratch =
        super::workdir::ScratchDir::create("ingest").map_err(command_error)?;
    if let Some(report) = progress {
        report("capturing episode…");
    }
    let enrich =
        super::create::podcast_enrich_setting().map_err(command_error)?;
    let dossier = dossier::prepare(
        &episode,
        &EpisodeOverrides::default(),
        &clock.date,
        scratch.path(),
        progress,
        None,
        enrich,
        true,
    )
    .map_err(dossier_ingest_error)?;
    for warning in &dossier.warnings {
        if let Some(report) = progress {
            report(&format!("warning: {warning}"));
        }
    }
    let key = episode.dedupe_key();
    let mut keys = vec![key.clone()];
    if url.dedupe_key != key {
        keys.push(url.dedupe_key.clone());
    }
    let identity = DefaultTargetIdentity::Url { keys, recorded };
    let stem = dossier.stem();
    let plan = plan_default_target(
        config,
        std::ffi::OsStr::new(&stem),
        INGEST_PODCAST_REF_TYPE,
        false,
        &identity,
    )
    .map_err(command_error)?;
    let final_stem = plan.stem.clone();
    if let Some(outcome) =
        outcome_for_refusing_hit(config, recorded, &key, Some(&plan.target))
            .or_else(|| {
                outcome_for_refusing_hit(
                    config,
                    recorded,
                    &url.dedupe_key,
                    Some(&plan.target),
                )
            })
    {
        return Ok((outcome, None));
    }
    let mut fields =
        vec![("source_url", MarkerValue::String(dossier.canonical_url()))];
    if let Some(author) = &dossier.author {
        fields.push(("author", MarkerValue::String(author.clone())));
    }
    if let Some(published) = &dossier.published {
        fields.push(("published", MarkerValue::String(published.clone())));
    }
    fields.push((
        super::FIELD_CAPTURED,
        MarkerValue::String(clock.stamp.clone()),
    ));
    let marker = compose_marker(
        INGEST_STATUS,
        parent,
        &dossier.title,
        Some(&final_stem),
        &fields,
    )
    .map_err(command_error)?;
    let rendered = dossier.render(tables).map_err(dossier_ingest_error)?;
    for warning in &rendered.warnings {
        if let Some(report) = progress {
            report(&format!("warning: {warning}"));
        }
    }
    let stripped =
        super::link_gate::gate_rendered_pdf(&rendered.pdf, &config.bob_dir)
            .map_err(|error| command_error(CommandError::new(error)))?;
    let info = PdfInfo {
        title: Some(dossier.title.clone()),
        author: dossier.pdf_author(),
    };
    stamp_and_install(&rendered.pdf, &plan.target, &marker, &info)
        .map_err(command_error)?;
    let source_pointer = super::web_source::persist_article_store_quiet(
        config,
        &plan,
        &rendered.pdf,
        &plan.target,
        rendered.source_html.as_deref(),
        rendered.code_anchors.as_deref(),
        dossier.canonical_url(),
        progress,
        &stripped,
    );
    let _ = scratch.path();
    Ok((
        clipped_created(
            vault_relative_path_value(config, &plan.target),
            INGEST_PODCAST_REF_TYPE.to_string(),
            Some(dossier.title),
            IngestRoute::Podcast,
            superseded_legacy,
        ),
        source_pointer,
    ))
}

/// File an Audible book through the shared dossier builder.
#[allow(clippy::too_many_arguments)]
fn ingest_audiobook_route(
    config: &Config,
    book: super::audible::AudibleLink,
    url: &WebUrl,
    recorded: &[super::sources::RecordedSource],
    superseded_legacy: Option<String>,
    parent: &str,
    progress: Option<&dyn Fn(&str)>,
) -> Result<(IngestOutcome, Option<String>), IngestError> {
    use super::audiobook::dossier::{self, BookOverrides};
    let (table_layout, table_prose_words) =
        super::create::table_layout_settings().map_err(command_error)?;
    let tables = super::clip_adapter::TablesSettings {
        layout: table_layout,
        prose_words: table_prose_words,
    };
    let clock = capture_clock();
    let scratch =
        super::workdir::ScratchDir::create("ingest").map_err(command_error)?;
    if let Some(report) = progress {
        report("capturing book…");
    }
    let chapters =
        super::create::audible_chapters_setting().map_err(command_error)?;
    let dossier = dossier::prepare(
        &book,
        &BookOverrides::default(),
        &clock.date,
        scratch.path(),
        chapters,
        progress,
    )
    .map_err(audiobook_ingest_error)?;
    for warning in &dossier.warnings {
        if let Some(report) = progress {
            report(&format!("warning: {warning}"));
        }
    }
    let key = dossier.canonical_url();
    let mut keys = vec![key.clone()];
    if url.dedupe_key != key {
        keys.push(url.dedupe_key.clone());
    }
    let identity = DefaultTargetIdentity::Url { keys, recorded };
    let stem = dossier.stem();
    let plan = plan_default_target(
        config,
        std::ffi::OsStr::new(&stem),
        INGEST_AUDIOBOOK_REF_TYPE,
        false,
        &identity,
    )
    .map_err(command_error)?;
    let final_stem = plan.stem.clone();
    if let Some(outcome) =
        outcome_for_refusing_hit(config, recorded, &key, Some(&plan.target))
            .or_else(|| {
                outcome_for_refusing_hit(
                    config,
                    recorded,
                    &url.dedupe_key,
                    Some(&plan.target),
                )
            })
    {
        return Ok((outcome, None));
    }
    let mut fields = super::create::audiobook_route::marker_fields(&dossier);
    fields.push((
        super::FIELD_CAPTURED,
        MarkerValue::String(clock.stamp.clone()),
    ));
    let marker = compose_marker(
        INGEST_STATUS,
        parent,
        &dossier.title,
        Some(&final_stem),
        &fields,
    )
    .map_err(command_error)?;
    let rendered = dossier.render(tables).map_err(audiobook_ingest_error)?;
    for warning in &rendered.warnings {
        if let Some(report) = progress {
            report(&format!("warning: {warning}"));
        }
    }
    let stripped =
        super::link_gate::gate_rendered_pdf(&rendered.pdf, &config.bob_dir)
            .map_err(|error| command_error(CommandError::new(error)))?;
    let info = PdfInfo {
        title: Some(dossier.title.clone()),
        author: dossier.pdf_author(),
    };
    stamp_and_install(&rendered.pdf, &plan.target, &marker, &info)
        .map_err(command_error)?;
    let snapshot = dossier.audible_snapshot();
    let source_pointer = super::web_source::persist_audiobook_store_quiet(
        config,
        &plan,
        &rendered.pdf,
        &plan.target,
        rendered.source_html.as_deref(),
        rendered.code_anchors.as_deref(),
        dossier.canonical_url(),
        &snapshot,
        progress,
        &stripped,
    );
    let _ = scratch.path();
    Ok((
        clipped_created(
            vault_relative_path_value(config, &plan.target),
            INGEST_AUDIOBOOK_REF_TYPE.to_string(),
            Some(dossier.title),
            IngestRoute::Audiobook,
            superseded_legacy,
        ),
        source_pointer,
    ))
}

/// File a YouTube video through the shared dossier builder.
#[allow(clippy::too_many_arguments)]
fn ingest_video_route(
    config: &Config,
    video: super::youtube::YouTubeVideo,
    url: &WebUrl,
    recorded: &[super::sources::RecordedSource],
    superseded_legacy: Option<String>,
    parent: &str,
    progress: Option<&dyn Fn(&str)>,
    prefetched_oembed: Option<&super::youtube::metadata::OembedFloor>,
) -> Result<(IngestOutcome, Option<String>), IngestError> {
    use super::youtube::dossier::{self, VideoOverrides};
    let (table_layout, table_prose_words) =
        super::create::table_layout_settings().map_err(command_error)?;
    let tables = super::clip_adapter::TablesSettings {
        layout: table_layout,
        prose_words: table_prose_words,
    };
    let clock = capture_clock();
    let scratch =
        super::workdir::ScratchDir::create("ingest").map_err(command_error)?;
    if let Some(report) = progress {
        report("capturing video…");
    }
    if let Some(warning) = &video.warning
        && let Some(report) = progress
    {
        report(&format!("warning: {warning}"));
    }
    let (enrich_auto, api_key) =
        super::create::youtube_settings().map_err(command_error)?;
    let dossier = dossier::prepare_with_overrides_and_oembed(
        &video.id,
        video.input_form,
        video.shared_at_seconds,
        enrich_auto,
        api_key.as_deref(),
        &VideoOverrides::default(),
        &clock.date,
        scratch.path(),
        progress,
        prefetched_oembed,
    )
    .map_err(youtube_ingest_error)?;
    for warning in &dossier.warnings {
        if let Some(report) = progress {
            report(&format!("warning: {warning}"));
        }
    }
    let key = dossier.canonical_url();
    let mut keys = vec![key.clone()];
    if url.dedupe_key != key {
        keys.push(url.dedupe_key.clone());
    }
    let identity = DefaultTargetIdentity::Url { keys, recorded };
    let stem = dossier.stem();
    let plan = plan_default_target(
        config,
        std::ffi::OsStr::new(&stem),
        INGEST_VIDEO_REF_TYPE,
        false,
        &identity,
    )
    .map_err(command_error)?;
    let final_stem = plan.stem.clone();
    if let Some(outcome) =
        outcome_for_refusing_hit(config, recorded, &key, Some(&plan.target))
            .or_else(|| {
                outcome_for_refusing_hit(
                    config,
                    recorded,
                    &url.dedupe_key,
                    Some(&plan.target),
                )
            })
    {
        return Ok((outcome, None));
    }
    let mut fields = super::create::youtube_route::marker_fields(&dossier);
    fields.push((
        super::FIELD_CAPTURED,
        MarkerValue::String(clock.stamp.clone()),
    ));
    let marker = compose_marker(
        INGEST_STATUS,
        parent,
        &dossier.metadata.title,
        Some(&final_stem),
        &fields,
    )
    .map_err(command_error)?;
    let rendered = dossier.render(tables).map_err(youtube_ingest_error)?;
    for warning in &rendered.warnings {
        if let Some(report) = progress {
            report(&format!("warning: {warning}"));
        }
    }
    let stripped =
        super::link_gate::gate_rendered_pdf(&rendered.pdf, &config.bob_dir)
            .map_err(|error| command_error(CommandError::new(error)))?;
    let info = PdfInfo {
        title: Some(dossier.metadata.title.clone()),
        author: dossier.pdf_author(),
    };
    stamp_and_install(&rendered.pdf, &plan.target, &marker, &info)
        .map_err(command_error)?;
    let snapshot = dossier.video_snapshot();
    let source_pointer = super::web_source::persist_video_store_quiet(
        config,
        &plan,
        &rendered.pdf,
        &plan.target,
        rendered.source_html.as_deref(),
        rendered.code_anchors.as_deref(),
        dossier.canonical_url(),
        &snapshot,
        progress,
        &stripped,
    );
    let _ = scratch.path();
    Ok((
        clipped_created(
            vault_relative_path_value(config, &plan.target),
            INGEST_VIDEO_REF_TYPE.to_string(),
            Some(dossier.metadata.title),
            IngestRoute::Video,
            superseded_legacy,
        ),
        source_pointer,
    ))
}

/// Map a refusing dedupe hit to its typed outcome.
fn outcome_for_refusing_hit(
    config: &Config,
    recorded: &[super::sources::RecordedSource],
    dedupe_key: &str,
    planned_target: Option<&Path>,
) -> Option<IngestOutcome> {
    let hit = super::sources::find_refusing_hit(
        recorded,
        dedupe_key,
        planned_target,
        false,
    )?;
    if hit.is_ref_note {
        Some(IngestOutcome::AlreadyInLibrary {
            note: vault_relative_path_value(config, &hit.path),
        })
    } else {
        Some(IngestOutcome::AlreadyQueued {
            pdf: vault_relative_path_value(config, &hit.path),
        })
    }
}

fn clipped_created(
    pdf: String,
    ref_type: String,
    title: Option<String>,
    route: IngestRoute,
    superseded_legacy: Option<String>,
) -> IngestOutcome {
    IngestOutcome::Created {
        pdf,
        ref_type,
        title,
        route,
        superseded_legacy,
        intake: CreatedIntake::Queued {
            reason: String::new(),
            detail: String::new(),
        },
    }
}

fn apply_intake(
    request: &IngestRequest,
    config: &Config,
    outcome: IngestOutcome,
    keep_reason: Option<&'static str>,
    source_pointer: Option<&str>,
) -> Result<IngestOutcome, IngestError> {
    let IngestOutcome::Created {
        pdf,
        ref_type,
        title,
        route,
        superseded_legacy,
        ..
    } = outcome
    else {
        return Ok(outcome);
    };
    let source = config.bob_dir.join(&pdf);
    let unit =
        if let Some(rel) = super::relative_inside(&source, &config.xlib_dir) {
            super::intake::IntakeUnit::Pdf {
                source: source.clone(),
                destination: config.lib_dir.join(rel),
            }
        } else if super::relative_inside(&source, &config.lib_dir).is_some() {
            super::intake::IntakeUnit::LibraryPdf {
                pdf: source.clone(),
            }
        } else {
            return Ok(IngestOutcome::Created {
                pdf,
                ref_type,
                title,
                route,
                superseded_legacy,
                intake: CreatedIntake::Queued {
                    reason: "outside_vault".to_string(),
                    detail: "clipped PDF is outside xlib and lib".to_string(),
                },
            });
        };
    let intake_outcome = super::intake::finish_intake(
        config,
        unit,
        super::intake::IntakeRequest {
            producer: request.producer,
            keep_reason,
            expected_source_pointer: source_pointer,
            dry_run: false,
            progress: request.progress,
            event_root_edit: None,
            occurrence_guard: None,
            book_birth: None,
            // Capture ref jobs and Keep ingest asynchronously, after the
            // gesture: not the create moment, so date-only.
            birth_minute: None,
            relate_to: None,
        },
    );
    Ok(map_created_intake(
        config,
        pdf,
        ref_type,
        title,
        route,
        superseded_legacy,
        intake_outcome,
    ))
}

fn map_created_intake(
    config: &Config,
    original_pdf: String,
    ref_type: String,
    title: Option<String>,
    route: IngestRoute,
    superseded_legacy: Option<String>,
    intake_outcome: super::intake::IntakeOutcome,
) -> IngestOutcome {
    let (pdf, intake) = match intake_outcome {
        super::intake::IntakeOutcome::Ingested {
            pdf,
            note,
            task_destination,
            ..
        } => (
            vault_relative_path_value(config, &pdf),
            CreatedIntake::Ingested {
                note: vault_relative_path_value(config, &note),
                reading_destination: task_destination
                    .as_ref()
                    .map(|path| vault_relative_path_value(config, path)),
            },
        ),
        super::intake::IntakeOutcome::Queued { reason, detail, .. } => (
            original_pdf,
            CreatedIntake::Queued {
                reason: reason.as_str().to_string(),
                detail,
            },
        ),
        super::intake::IntakeOutcome::Kept { why } => (
            original_pdf,
            CreatedIntake::Queued {
                reason: "kept".to_string(),
                detail: why,
            },
        ),
        super::intake::IntakeOutcome::Incomplete { error } => {
            let lib_pdf = xlib_to_lib_pdf(config, &original_pdf);
            (
                vault_relative_path_value(config, &lib_pdf),
                CreatedIntake::Queued {
                    reason: "incomplete".to_string(),
                    detail: error,
                },
            )
        }
        super::intake::IntakeOutcome::WouldIngest { .. }
        | super::intake::IntakeOutcome::WouldKeep { .. } => (
            original_pdf,
            CreatedIntake::Queued {
                reason: "kept".to_string(),
                detail: "dry run".to_string(),
            },
        ),
    };
    IngestOutcome::Created {
        pdf,
        ref_type,
        title,
        route,
        superseded_legacy,
        intake,
    }
}

fn xlib_to_lib_pdf(config: &Config, relative: &str) -> PathBuf {
    let source = config.bob_dir.join(relative);
    if let Some(rel) = super::relative_inside(&source, &config.xlib_dir) {
        config.lib_dir.join(rel)
    } else {
        source
    }
}

#[allow(clippy::too_many_arguments)]
fn ingest_pdf_url_route(
    config: &Config,
    url: &WebUrl,
    downloaded: &Path,
    scratch: &mut super::workdir::ScratchDir,
    recorded: &[super::sources::RecordedSource],
    superseded_legacy: Option<String>,
    parent: &str,
    progress: Option<&dyn Fn(&str)>,
    listen: Option<&ListenCommand>,
) -> Result<IngestOutcome, IngestError> {
    let clock = capture_clock();
    let pdf_plan = super::pdf_target::plan_pdf_url(
        url,
        downloaded,
        None,
        None,
        None,
        None,
        &clock.stamp,
        &clock.date,
        progress,
    )
    .map_err(command_error)?;
    let identity = DefaultTargetIdentity::Url {
        keys: vec![url.dedupe_key.clone()],
        recorded,
    };
    let target_plan = plan_default_target(
        config,
        std::ffi::OsStr::new(&pdf_plan.stem),
        INGEST_PDF_REF_TYPE,
        false,
        &identity,
    )
    .map_err(command_error)?;
    let final_stem = target_plan.stem.clone();
    if let Some(outcome) = outcome_for_refusing_hit(
        config,
        recorded,
        &url.dedupe_key,
        Some(&target_plan.target),
    ) {
        return Ok(outcome);
    }
    let library_hint: Option<&Path> = match &target_plan.workflow {
        super::stamp::TargetWorkflow::Intake {
            library_destination,
        } => Some(library_destination),
        _ => None,
    };
    super::pdf_target::refuse_marked_pdf(downloaded, library_hint)
        .map_err(command_error)?;
    let id = Some(final_stem);
    let marker = super::pdf_target::compose_pdf_marker(
        INGEST_STATUS,
        parent,
        &pdf_plan,
        id.as_deref(),
        None,
    )
    .map_err(command_error)?;
    let info = PdfInfo {
        title: Some(pdf_plan.title.clone()),
        author: pdf_plan.author.clone(),
    };
    // With --listen `{target}` is the cleaned URL and `{pdf}` is the
    // downloaded scratch copy, matching CLI create.
    if let Some(command) = listen {
        stamp_listen_and_install_for_ingest(
            scratch,
            &target_plan,
            command,
            &url.cleaned,
            downloaded,
            &pdf_plan.title,
            &url.cleaned,
            downloaded,
            &marker,
            &info,
            progress,
        )?;
    } else {
        let (stamped, page_count) = super::pdf_target::stamp_pdf_to_scratch(
            downloaded, scratch, &marker, &info,
        )
        .map_err(command_error)?;
        super::pdf_target::install_stamped_pdf(
            &stamped,
            &target_plan.target,
            None,
            page_count,
        )
        .map_err(command_error)?;
    }
    Ok(clipped_created(
        vault_relative_path_value(config, &target_plan.target),
        INGEST_PDF_REF_TYPE.to_string(),
        Some(pdf_plan.title),
        IngestRoute::Pdf,
        superseded_legacy,
    ))
}

#[allow(clippy::too_many_arguments)]
fn ingest_arxiv_route(
    config: &Config,
    paper: &ArxivPaper,
    url: &WebUrl,
    recorded: &[super::sources::RecordedSource],
    superseded_legacy: Option<String>,
    parent: &str,
    progress: Option<&dyn Fn(&str)>,
    listen: Option<&ListenCommand>,
) -> Result<IngestOutcome, IngestError> {
    let clock = capture_clock();
    let scratch =
        super::workdir::ScratchDir::create("ingest").map_err(command_error)?;
    let dest = scratch.path().join("arxiv.pdf");
    let pdf_url = paper.pdf_url();
    let fetch = super::fetch::fetch_url(&pdf_url, &dest, 300, None).map_err(
        |error| {
            ingest_error(
                format!("fetch arXiv PDF {pdf_url}: {}", error.message()),
                error.hint().map(str::to_string),
            )
        },
    )?;
    if !(200..300).contains(&fetch.status) {
        let message =
            format!("server returned HTTP {} for {pdf_url}", fetch.status);
        return Err(ingest_error(message, None));
    }
    if !super::target::file_starts_with_pdf(&dest) {
        return Err(ingest_error(
            format!("server said PDF but sent something else: {pdf_url}"),
            None,
        ));
    }
    let (metadata, warning) =
        super::arxiv::fetch_metadata(paper, scratch.path(), None);
    if let Some(warning) = warning
        && let Some(report) = progress
    {
        report(&format!("warning: {warning}"));
    }
    let pdf_plan = super::pdf_target::plan_arxiv(
        paper,
        None,
        None,
        None,
        None,
        metadata.as_ref(),
        &dest,
        &clock.stamp,
        progress,
    )
    .map_err(command_error)?;
    let key = paper.dedupe_key();
    let identity = DefaultTargetIdentity::Url {
        keys: vec![key.clone(), url.dedupe_key.clone()],
        recorded,
    };
    let target_plan = plan_default_target(
        config,
        std::ffi::OsStr::new(&pdf_plan.stem),
        INGEST_PDF_REF_TYPE,
        false,
        &identity,
    )
    .map_err(command_error)?;
    let final_stem = target_plan.stem.clone();
    if let Some(outcome) = outcome_for_refusing_hit(
        config,
        recorded,
        &key,
        Some(&target_plan.target),
    )
    .or_else(|| {
        outcome_for_refusing_hit(
            config,
            recorded,
            &url.dedupe_key,
            Some(&target_plan.target),
        )
    }) {
        return Ok(outcome);
    }
    let library_hint: Option<&Path> = match &target_plan.workflow {
        super::stamp::TargetWorkflow::Intake {
            library_destination,
        } => Some(library_destination),
        _ => None,
    };
    super::pdf_target::refuse_marked_pdf(&dest, library_hint)
        .map_err(command_error)?;
    let id = Some(final_stem);
    let marker = super::pdf_target::compose_pdf_marker(
        INGEST_STATUS,
        parent,
        &pdf_plan,
        id.as_deref(),
        None,
    )
    .map_err(command_error)?;
    let info = PdfInfo {
        title: Some(pdf_plan.title.clone()),
        author: pdf_plan.author.clone(),
    };
    // With --listen `{target}` is the cleaned URL (the listen renderer does
    // its own arXiv rewrite) and `{pdf}` is the fetched scratch copy.
    if let Some(command) = listen {
        // `dest` lives in a function-local scratch that would drop before
        // install; move it into the outer scratch's namespace by copying
        // to a stable path. Simplest: use `dest` directly since `scratch`
        // below is a different dir – copy to the outer scratch via the
        // helper's scratch param by reusing `dest` as stamp source while
        // the helper uses its own scratch for stamped output. To keep
        // lifetimes simple, create the listen flow against the local
        // `scratch` variable (shadowed) – we need a mutable scratch for
        // the helper, so use a new scratch for stamping.
        // Actually `dest` is inside the local `scratch` dir which lives
        // until return, so passing `&mut scratch` (local) works if we
        // shadow: the helper needs `&mut ScratchDir`; we have `scratch`
        // (local) – but it was moved? No, `scratch` is local mut, `dest`
        // borrows from it. We need a second scratch for stamped output to
        // avoid borrowing conflicts: reuse the same `scratch` by cloning
        // `dest` path (it lives as long as `scratch`).
        let mut listen_scratch =
            super::workdir::ScratchDir::create("ingest-listen")
                .map_err(command_error)?;
        // Copy the fetched PDF into the listen scratch as the unstamped
        // source so the helper's stamp/output paths are stable.
        let staged = listen_scratch.path().join("arxiv-source.pdf");
        std::fs::copy(&dest, &staged).map_err(|error| {
            ingest_error(
                format!("stage arXiv PDF {}: {error}", dest.display()),
                None,
            )
        })?;
        stamp_listen_and_install_for_ingest(
            &mut listen_scratch,
            &target_plan,
            command,
            &url.cleaned,
            &staged,
            &pdf_plan.title,
            &url.cleaned,
            &staged,
            &marker,
            &info,
            progress,
        )?;
    } else {
        let (stamped, page_count) = super::pdf_target::stamp_pdf_to_scratch(
            &dest, &scratch, &marker, &info,
        )
        .map_err(command_error)?;
        super::pdf_target::install_stamped_pdf(
            &stamped,
            &target_plan.target,
            None,
            page_count,
        )
        .map_err(command_error)?;
    }
    Ok(clipped_created(
        vault_relative_path_value(config, &target_plan.target),
        INGEST_PDF_REF_TYPE.to_string(),
        Some(pdf_plan.title),
        IngestRoute::Arxiv,
        superseded_legacy,
    ))
}

#[allow(clippy::too_many_arguments)]
fn ingest_article_route(
    config: &Config,
    url: &WebUrl,
    recorded: &[super::sources::RecordedSource],
    superseded_legacy: Option<String>,
    parent: &str,
    progress: Option<&dyn Fn(&str)>,
    listen: Option<&ListenCommand>,
) -> Result<(IngestOutcome, Option<String>), IngestError> {
    // Fail fast when the stem is already known, mirroring the web-article engine.
    if let Some(stem) = stem_from_url(url) {
        let pre_identity = DefaultTargetIdentity::Url {
            keys: vec![url.dedupe_key.clone()],
            recorded,
        };
        let pre_plan = plan_default_target(
            config,
            std::ffi::OsStr::new(&stem),
            INGEST_ARTICLE_REF_TYPE,
            false,
            &pre_identity,
        )
        .map_err(command_error)?;
        if let Some(outcome) = outcome_for_refusing_hit(
            config,
            recorded,
            &url.dedupe_key,
            Some(&pre_plan.target),
        ) {
            return Ok((outcome, None));
        }
    }
    let workdir =
        super::workdir::ScratchDir::create("ingest").map_err(command_error)?;
    let out_pdf = workdir.path().join("render.pdf");
    let clock = capture_clock();
    let (table_layout, table_prose_words) =
        super::create::table_layout_settings().map_err(command_error)?;
    let client = ClipAdapterClient::resolve().map_err(|failure| {
        ingest_error(failure.message.clone(), failure.hint.clone())
    })?;
    if let Some(report) = progress {
        report(&format!("capturing {}…", url.host));
    }
    let request = CaptureRequest::new(
        url.cleaned.clone(),
        None,
        workdir.path().to_string_lossy().into_owned(),
        out_pdf.to_string_lossy().into_owned(),
        false,
        clock.date.clone(),
        MetadataOverrides::default(),
        super::clip_adapter::TablesSettings {
            layout: table_layout,
            prose_words: table_prose_words,
        },
    );
    let response = client.capture(&request).map_err(|failure| {
        ingest_error(failure.message.clone(), failure.hint.clone())
    })?;
    let is_direct_pdf = response.kind.as_deref() == Some("pdf");
    let stripped = super::link_gate::gate_capture_pdf(
        &out_pdf,
        response.kind.as_deref(),
        &config.bob_dir,
    )
    .map_err(|error| command_error(CommandError::new(error)))?;
    let mut extracted_title = response.title.clone();
    if extracted_title.is_none() && is_direct_pdf {
        let stem_hint = stem_from_url(url).unwrap_or_default();
        extracted_title =
            super::pdf_meta::pdf_info_metadata(&out_pdf, &stem_hint).0;
    }
    let stem = stem_from_url(url)
        .or_else(|| extracted_title.as_ref().map(|title| title_stem(title)))
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}_{}",
                url.host.replace('.', "_"),
                clock.date.replace('-', "")
            )
        });
    let title = extracted_title
        .or_else(|| Some(humanize_stem(&stem)))
        .filter(|title| !title.is_empty())
        .ok_or_else(|| {
            ingest_error(
                "could not derive a title for the capture".to_string(),
                None,
            )
        })?;
    let author = response.author.clone();
    let published = response.published.clone();
    let final_identity = DefaultTargetIdentity::Url {
        keys: vec![url.dedupe_key.clone()],
        recorded,
    };
    let plan = plan_default_target(
        config,
        std::ffi::OsStr::new(&stem),
        INGEST_ARTICLE_REF_TYPE,
        false,
        &final_identity,
    )
    .map_err(command_error)?;
    let final_stem = plan.stem.clone();
    let marker = compose_marker(
        INGEST_STATUS,
        parent,
        &title,
        Some(&final_stem),
        &[
            ("source_url", MarkerValue::String(url.cleaned.clone())),
            (
                "author",
                MarkerValue::String(author.clone().unwrap_or_default()),
            ),
            (
                "published",
                MarkerValue::String(published.clone().unwrap_or_default()),
            ),
            ("captured", MarkerValue::String(clock.stamp.clone())),
        ],
    )
    .map_err(command_error)?;
    if let Some(outcome) = outcome_for_refusing_hit(
        config,
        recorded,
        &url.dedupe_key,
        Some(&plan.target),
    ) {
        return Ok((outcome, None));
    }
    let info = PdfInfo {
        title: Some(title.clone()),
        author: author.clone(),
    };
    // With --listen the staged render doubles as the narration source:
    // `{target}` and `{pdf}` are the scratch render PDF, matching CLI.
    if let Some(command) = listen {
        let mut listen_scratch =
            super::workdir::ScratchDir::create("ingest-listen")
                .map_err(command_error)?;
        let target_display = out_pdf.display().to_string();
        stamp_listen_and_install_for_ingest(
            &mut listen_scratch,
            &plan,
            command,
            &target_display,
            &out_pdf,
            &title,
            &url.cleaned,
            &out_pdf,
            &marker,
            &info,
            progress,
        )?;
    } else {
        stamp_and_install(&out_pdf, &plan.target, &marker, &info)
            .map_err(command_error)?;
    }
    // The converted source view is stored write-once with its catalog,
    // exactly as create stores it, but quietly: warnings go through
    // `progress`. The verified pointer rides intake, and a queued birth
    // adopts the store by PDF digest when `bob ref scan` files the note.
    // The source view lives in the workdir, which stays alive until here.
    let source_pointer = super::web_source::persist_article_store_quiet(
        config,
        &plan,
        &out_pdf,
        &plan.target,
        response.source_html.as_deref(),
        response.code_anchors.as_deref(),
        response
            .final_url
            .clone()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| url.cleaned.clone()),
        progress,
        &stripped,
    );
    // Keep the workdir alive until after install; cleanup via drop.
    let _ = workdir.path();
    Ok((
        clipped_created(
            vault_relative_path_value(config, &plan.target),
            INGEST_ARTICLE_REF_TYPE.to_string(),
            Some(title),
            IngestRoute::Article,
            superseded_legacy,
        ),
        source_pointer,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::path::PathBuf;

    fn test_root(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "bob-ingest-test-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0),
        ));
        fs::create_dir_all(&dir).expect("create ingest test dir");
        dir
    }

    #[test]
    fn ingest_default_target_reserves_reference_ids_across_types() {
        let root = test_root("cross-type-id");
        let reference = root.join("ref/blogs/old-name.md");
        fs::create_dir_all(reference.parent().expect("ref parent"))
            .expect("create reference type directory");
        fs::write(&reference, "---\nid: paper\ntitle: Existing\n---\n")
            .expect("write reference note");
        let config = Config {
            bob_dir: root.clone(),
            lib_dir: root.join("lib"),
            ref_dir: root.join("ref"),
            xlib_dir: root.join("xlib"),
        };

        let plan = plan_default_target(
            &config,
            std::ffi::OsStr::new("paper"),
            INGEST_PDF_REF_TYPE,
            false,
            &DefaultTargetIdentity::AlwaysDifferent,
        )
        .expect("ingest should suffix the cross-type id collision");

        assert_eq!(plan.stem, "paper_2");
        assert_eq!(plan.target, root.join("xlib/papers/paper_2.pdf"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn error_kinds_and_retryable_flags() {
        let cases = [
            ("network: down", IngestErrorKind::Network, true),
            ("timeout: slow", IngestErrorKind::Timeout, true),
            ("browser: no chrome", IngestErrorKind::Browser, true),
            ("blocked: wall", IngestErrorKind::Blocked, false),
            ("thin: empty", IngestErrorKind::Thin, false),
            ("render: broken", IngestErrorKind::Render, false),
            ("curl command not found: curl", IngestErrorKind::Dependency, true),
            (
                "uv was not found on PATH",
                IngestErrorKind::Dependency,
                true,
            ),
            (
                "server returned HTTP 503 for https://example.com/a",
                IngestErrorKind::HttpStatus,
                true,
            ),
            (
                "server returned HTTP 404 for https://example.com/a",
                IngestErrorKind::HttpStatus,
                false,
            ),
            (
                "server returned HTTP 429 for https://example.com/a",
                IngestErrorKind::HttpStatus,
                true,
            ),
            (
                "server said PDF but sent something else: https://example.com/a",
                IngestErrorKind::UnsupportedContent,
                false,
            ),
            (
                "refusing to create x because the library destination already exists",
                IngestErrorKind::Collision,
                false,
            ),
            (
                "already captured as x (title report)",
                IngestErrorKind::Collision,
                false,
            ),
            (
                "already queued in x; pass --force to overwrite it",
                IngestErrorKind::Collision,
                false,
            ),
            ("invalid URL \"x\": bad", IngestErrorKind::InvalidUrl, false),
            (
                "curl failed (exit 9) for https://example.com/a",
                IngestErrorKind::Network,
                true,
            ),
            (
                "curl failed (exit 9): boom",
                IngestErrorKind::Network,
                true,
            ),
            ("anything else", IngestErrorKind::Internal, false),
        ];
        for (message, kind, retryable) in cases {
            let error = ingest_error(message.to_string(), None);
            assert_eq!(error.kind, kind, "{message}");
            assert_eq!(error.retryable(), retryable, "{message}");
            assert_eq!(error.kind.as_str(), error.kind.as_str());
        }
    }

    #[test]
    fn audiobook_refusals_are_permanent_and_carry_the_create_hint() {
        use super::super::audiobook::dossier::DossierError;
        use super::super::audiobook::metadata::AudiobookError;
        for error in [
            AudiobookError::Series {
                asin: "1250834384".to_string(),
            },
            AudiobookError::Podcast {
                asin: "1250834384".to_string(),
            },
            AudiobookError::NoMetadata {
                asin: "1250834384".to_string(),
            },
        ] {
            let expected_message = error.message();
            let expected_hint = error.hint();
            let mapped = audiobook_ingest_error(DossierError::Metadata(error));
            assert_eq!(
                mapped.kind,
                IngestErrorKind::UnsupportedContent,
                "{expected_message}",
            );
            assert_eq!(mapped.message, expected_message);
            assert_eq!(mapped.hint, expected_hint);
            assert!(!mapped.retryable(), "{expected_message}");
        }
    }

    #[test]
    fn audiobook_http_status_keeps_classified_retryable_kind() {
        use super::super::audiobook::dossier::DossierError;
        use super::super::audiobook::metadata::AudiobookError;
        let retryable = audiobook_ingest_error(DossierError::Metadata(
            AudiobookError::HttpStatus {
                asin: "1250834384".to_string(),
                status: 503,
            },
        ));
        assert_eq!(retryable.kind, IngestErrorKind::HttpStatus);
        assert!(retryable.retryable());
        assert_eq!(retryable.hint.as_deref(), Some("retry later"));

        let permanent = audiobook_ingest_error(DossierError::Metadata(
            AudiobookError::HttpStatus {
                asin: "1250834384".to_string(),
                status: 404,
            },
        ));
        assert_eq!(permanent.kind, IngestErrorKind::HttpStatus);
        assert!(!permanent.retryable());
    }

    #[test]
    fn fetch_hint_splits_out_of_message() {
        let raw = "server returned HTTP 404 for https://example.com/a\nhint: save the page from a browser and pass --html FILE";
        let error =
            command_error(super::super::CommandError::new(raw.to_string()));
        assert_eq!(
            error.message,
            "server returned HTTP 404 for https://example.com/a"
        );
        assert!(!error.message.contains('\n'));
        assert_eq!(
            error.hint.as_deref(),
            Some("save the page from a browser and pass --html FILE")
        );
    }

    #[test]
    fn fallback_note_quoting_truncation_and_escaping() {
        // Bare URLs stay unquoted.
        let error = ingest_error("blocked: no entry".to_string(), None);
        assert_eq!(
            error.fallback_note("https://example.com/post", "mac_inbox", false),
            "⚠️ Clip failed (blocked): blocked: no entry · retry: bob ref create https://example.com/post -P mac_inbox",
        );
        // Query strings need single quotes.
        assert!(error
            .fallback_note("https://example.com/a?b=1&c=2", "mac_inbox", false)
            .ends_with(
                "bob ref create 'https://example.com/a?b=1&c=2' -P mac_inbox"
            ),);
        // Embedded quotes use '\''.
        assert!(error
            .fallback_note("https://example.com/a'b", "mac_inbox", false)
            .ends_with(
                "bob ref create 'https://example.com/a'\\''b' -P mac_inbox"
            ),);
        // Only the first line survives, whitespace-collapsed, truncated.
        let long = format!("line one\nline two {}", "x".repeat(200));
        let long_note = ingest_error(long, None).fallback_note(
            "https://example.com/post",
            "mac_inbox",
            false,
        );
        assert!(long_note.contains("line one"));
        assert!(!long_note.contains("line two"));
        let long_first = format!("{} tail", "x".repeat(200));
        let long_first_note = ingest_error(long_first, None).fallback_note(
            "https://example.com/post",
            "mac_inbox",
            false,
        );
        let long_first_part = long_first_note
            .split("Clip failed (internal): ")
            .nth(1)
            .unwrap_or_default()
            .split(" · retry:")
            .next()
            .unwrap_or_default();
        assert_eq!(long_first_part, format!("{}…", "x".repeat(120)));
        let multi = ingest_error("first   line\nsecond line".to_string(), None);
        assert!(multi
            .fallback_note("https://example.com/post", "mac_inbox", false)
            .contains("first line · retry:"),);
        let huge = ingest_error(format!("{} end", "y".repeat(200)), None);
        let note =
            huge.fallback_note("https://example.com/post", "mac_inbox", false);
        let message_part = note
            .split("Clip failed (internal): ")
            .nth(1)
            .unwrap_or_default()
            .split(" · retry:")
            .next()
            .unwrap_or_default();
        assert!(message_part.ends_with('…'));
        assert!(message_part.chars().count() <= 121);
        // Keep child-text escaping applies (leading `#task` is escaped).
        let tasky = ingest_error("#task list".to_string(), None);
        assert!(tasky
            .fallback_note("https://example.com/post", "mac_inbox", false)
            .contains("\\#task list"),);
        // A bullet-start checkbox is escaped, so pasted text never becomes
        // a requirement.
        let checkbox = ingest_error("[ ] follow up".to_string(), None);
        assert!(checkbox
            .fallback_note("https://example.com/post", "mac_inbox", false)
            .contains("\\[ ] follow up"),);
    }

    #[test]
    fn for_vault_agrees_with_from_matches() {
        let root = test_root("for-vault");
        let vault = root.join("vault");
        let matches = super::super::create::command()
            .try_get_matches_from([
                "create",
                "report.md",
                "-b",
                vault.to_str().expect("utf8 vault"),
            ])
            .expect("parse create matches");
        let from_matches = Config::from_matches(&matches);
        let for_vault = Config::for_vault(&vault);
        assert_eq!(from_matches, for_vault);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn second_ingest_waits_for_the_lock() {
        use std::sync::{Arc, Barrier};
        use std::time::Duration;
        let dir = test_root("ingest-lock");
        let ref_dir = dir.join("ref");
        let held = lock_ingest_at(&ref_dir, None).expect("take ingest lock");
        let entered = Arc::new(Barrier::new(2));
        let entered_child = Arc::clone(&entered);
        let progress_seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let progress_child = Arc::clone(&progress_seen);
        let handle = std::thread::spawn(move || {
            entered_child.wait();
            let _guard = lock_ingest_at(
                &ref_dir,
                Some(&|line: &str| {
                    progress_child
                        .lock()
                        .expect("lock progress")
                        .push(line.to_string());
                }),
            )
            .expect("second lock");
        });
        entered.wait();
        std::thread::sleep(Duration::from_millis(200));
        drop(held);
        handle.join().expect("join waiter");
        let seen = progress_seen.lock().expect("read progress").clone();
        assert_eq!(seen, vec!["waiting for another clip…".to_string()]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn already_in_library_needs_no_network() {
        let root = test_root("already-in-library");
        let vault = root.join("vault");
        let note_dir = vault.join("ref/papers");
        fs::create_dir_all(&note_dir).expect("create ref dir");
        fs::write(
            note_dir.join("post.md"),
            "---\ntitle: Post\nsource_url: https://example.com/post\nsource_pdf: lib/papers/post.pdf\n---\n\n# Post\n",
        )
        .expect("write ref note");
        let request = IngestRequest {
            bob_dir: &vault,
            url: "https://example.com/post",
            original: "https://example.com/post",
            parent: "mac_inbox",
            listen: false,
            producer: "bob ref jobs run",
            progress: None,
        };
        match ingest_url(&request).expect("ingest library hit") {
            IngestOutcome::AlreadyInLibrary { note } => {
                assert!(note.ends_with("post.md"), "{note}");
            }
            other => panic!("expected AlreadyInLibrary, got {other:?}"),
        }
        // An invalid URL is a typed invalid_url error, never a panic.
        let bad = IngestRequest {
            bob_dir: &vault,
            url: "not a url",
            original: "not a url",
            parent: "mac_inbox",
            listen: false,
            producer: "bob ref jobs run",
            progress: None,
        };
        let error = ingest_url(&bad).expect_err("invalid URL must fail");
        assert_eq!(error.kind, IngestErrorKind::InvalidUrl);
        assert!(!error.retryable());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn spotify_links_resolve_dedupe_and_refuse_before_the_lock() {
        use super::super::spotify::tests::{
            short_link_test_dir, write_short_link_curl,
        };
        let root = short_link_test_dir("ingest");
        let fake = write_short_link_curl(&root);
        let _guard = crate::native::env::TestEnvGuard::set(&[
            (
                super::super::fetch::ENV_CURL_OVERRIDE,
                Some(fake.as_os_str()),
            ),
            (
                super::super::fetch::ENV_RESOLVE_OVERRIDE,
                Some(std::ffi::OsStr::new("*=203.0.113.1")),
            ),
        ]);
        let vault = root.join("vault");
        let note_dir = vault.join("ref/blogs");
        fs::create_dir_all(&note_dir).expect("create ref dir");
        // The legacy share-token record is the same episode.
        fs::write(
            note_dir.join("4ugvfwty2i8hgagsvt7pjc.md"),
            "---\ntitle: Episode\nsource_url: \"https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC?si=wMZ6dnubS8ib7JhCQ-6vLQ&sci=spotify%3Acard-config%3A2A4FnHWC7nYa7BcALmtBOK\"\nsource_pdf: lib/blogs/4ugvfwty2i8hgagsvt7pjc.pdf\n---\n",
        )
        .expect("write legacy ref note");
        let request = |url: &'static str| IngestRequest {
            bob_dir: &vault,
            url,
            original: url,
            parent: "mac_inbox",
            listen: false,
            producer: "bob ref jobs run",
            progress: None,
        };
        for url in [
            "https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC",
            // A short link resolves before both dedupe probes.
            "https://spotify.link/episode",
        ] {
            match ingest_url(&request(url)).expect("library hit") {
                IngestOutcome::AlreadyInLibrary { note } => {
                    assert!(
                        note.ends_with("4ugvfwty2i8hgagsvt7pjc.md"),
                        "{note}"
                    );
                }
                other => {
                    panic!("{url}: expected AlreadyInLibrary, got {other:?}")
                }
            }
        }
        for (url, message, hint) in [
            (
                "https://spotify.link/show",
                "Spotify show links are not references: https://open.spotify.com/show/4UgVFWty2I8hGAgSvT7pjC",
                "capture one episode (⋯ → Share → Copy link); follow the show as a record in your podcasts album (docs/records.md)",
            ),
            (
                "https://open.spotify.com/track/4UgVFWty2I8hGAgSvT7pjC",
                "Spotify music links are not references: https://open.spotify.com/track/4UgVFWty2I8hGAgSvT7pjC",
                "bob files Spotify podcast episodes only",
            ),
            (
                "https://spotify.link/home",
                "could not resolve Spotify short link https://spotify.link/home to an open.spotify.com link",
                "open it in Spotify and share the open.spotify.com link instead",
            ),
        ] {
            let error = ingest_url(&request(url)).expect_err("refused");
            assert_eq!(error.kind, IngestErrorKind::UnsupportedContent, "{url}");
            assert!(!error.retryable(), "{url}");
            assert_eq!(error.message, message, "{url}");
            assert_eq!(error.hint.as_deref(), Some(hint), "{url}");
        }
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn dossier_failures_keep_typed_kinds() {
        use super::super::fetch::FetchError;
        use super::super::podcast::dossier::DossierError;
        use super::super::podcast::metadata::EpisodeError;
        let id = "abc".to_string();
        let cases = [
            (
                DossierError::Episode(EpisodeError::NotFound { id: id.clone() }),
                IngestErrorKind::HttpStatus,
                false,
            ),
            (
                DossierError::Episode(EpisodeError::HttpStatus {
                    id: id.clone(),
                    status: 429,
                }),
                IngestErrorKind::HttpStatus,
                true,
            ),
            (
                DossierError::Episode(EpisodeError::HttpStatus {
                    id: id.clone(),
                    status: 503,
                }),
                IngestErrorKind::HttpStatus,
                true,
            ),
            (
                DossierError::Episode(EpisodeError::HttpStatus {
                    id: id.clone(),
                    status: 400,
                }),
                IngestErrorKind::HttpStatus,
                false,
            ),
            (
                DossierError::Episode(EpisodeError::Fetch {
                    id: id.clone(),
                    error: FetchError::new(
                        "timed out fetching https://open.spotify.com/episode/abc",
                    ),
                }),
                IngestErrorKind::Timeout,
                true,
            ),
            (
                DossierError::Episode(EpisodeError::Fetch {
                    id: id.clone(),
                    error: FetchError::new("could not connect"),
                }),
                IngestErrorKind::Network,
                true,
            ),
            (
                DossierError::Episode(EpisodeError::NoMetadata {
                    id: id.clone(),
                }),
                IngestErrorKind::Thin,
                false,
            ),
            (
                DossierError::Render {
                    message: "browser: chrome crashed".into(),
                    hint: None,
                },
                IngestErrorKind::Browser,
                true,
            ),
            (
                DossierError::Render {
                    message: "render: empty PDF".into(),
                    hint: None,
                },
                IngestErrorKind::Render,
                false,
            ),
            (
                DossierError::Io {
                    message: "disk full".into(),
                },
                IngestErrorKind::Internal,
                false,
            ),
        ];
        for (error, kind, retryable) in cases {
            let mapped = dossier_ingest_error(error.clone());
            assert_eq!(mapped.kind, kind, "{error:?}");
            assert_eq!(mapped.retryable(), retryable, "{error:?}");
        }
    }

    #[test]
    fn youtube_metadata_ingest_error_preserves_retryability() {
        use super::super::youtube::metadata::YoutubeError;
        let video_id = "CikQoscoTsQ".to_string();
        let cases = [
            (
                YoutubeError::UnsupportedContent {
                    video_id: video_id.clone(),
                    detail: "HTTP 404".into(),
                },
                IngestErrorKind::UnsupportedContent,
                false,
            ),
            (
                YoutubeError::HttpStatus {
                    video_id: video_id.clone(),
                    status: 503,
                },
                IngestErrorKind::HttpStatus,
                true,
            ),
            (
                YoutubeError::HttpStatus {
                    video_id: video_id.clone(),
                    status: 404,
                },
                IngestErrorKind::HttpStatus,
                false,
            ),
            (
                YoutubeError::Fetch {
                    video_id: video_id.clone(),
                    message: "timed out fetching oEmbed".into(),
                },
                IngestErrorKind::Timeout,
                true,
            ),
            (
                YoutubeError::Fetch {
                    video_id,
                    message: "could not connect".into(),
                },
                IngestErrorKind::Network,
                true,
            ),
        ];
        for (error, kind, retryable) in cases {
            let mapped = youtube_metadata_ingest_error(error.clone());
            assert_eq!(mapped.kind, kind, "{error:?}");
            assert_eq!(mapped.retryable(), retryable, "{error:?}");
        }
    }

    #[test]
    fn youtube_ingest_error_maps_render_and_io() {
        use super::super::youtube::dossier::DossierError;
        let browser = youtube_ingest_error(DossierError::Render {
            message: "browser: chrome crashed".into(),
            hint: Some("retry".into()),
        });
        assert_eq!(browser.kind, IngestErrorKind::Browser);
        assert!(browser.retryable());

        let render = youtube_ingest_error(DossierError::Render {
            message: "render: empty PDF".into(),
            hint: None,
        });
        assert_eq!(render.kind, IngestErrorKind::Render);
        assert!(!render.retryable());

        let io = youtube_ingest_error(DossierError::Io {
            message: "disk full".into(),
        });
        assert_eq!(io.kind, IngestErrorKind::Internal);
        assert!(!io.retryable());
        assert_eq!(IngestRoute::Video.as_str(), "video");
    }
}
