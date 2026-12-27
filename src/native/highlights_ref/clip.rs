//! Web-article capture engine behind `bob ref create <article URL>`.
//!
//! It captures reader-mode HTML through the pinned web-clip adapter
//! (protocol v1), stamps the rendered PDF with provenance, and installs
//! it into the Highlights intake. Create-time intake writes the ref
//! note unless the PDF is kept or queued.

use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use super::note::capture_clock;
use super::{clip_adapter::*, clip_url::*, pdf_meta::*, sources::*};
use super::{
    compose_marker, plan_default_target, plan_exact_output,
    stamp_and_install_with, stamp_and_install_with_listen, CommandError,
    Config, DefaultTargetIdentity, MarkerValue, PdfInfo, ScratchDir,
    TargetPlan, TargetWorkflow,
};
use crate::native::style::Styler;

/// A clip failure: the message goes after `error:`, the hint after `hint:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ClipError {
    message: String,
    hint: Option<String>,
    exit_code: Option<i32>,
}

impl ClipError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            hint: None,
            exit_code: None,
        }
    }
}

impl From<CommandError> for ClipError {
    fn from(error: CommandError) -> Self {
        Self {
            message: error.message,
            hint: None,
            exit_code: error.exit_code,
        }
    }
}

impl From<ClipError> for CommandError {
    fn from(error: ClipError) -> Self {
        let base = match error.hint {
            Some(hint) => Self::new(format!("{}\nhint: {hint}", error.message)),
            None => Self::new(error.message),
        };
        match error.exit_code {
            Some(code) => base.with_exit_code(code),
            None => base,
        }
    }
}

impl From<SourcesError> for ClipError {
    fn from(error: SourcesError) -> Self {
        Self {
            message: error.message,
            hint: error.hint,
            exit_code: None,
        }
    }
}

impl From<AdapterFailure> for ClipError {
    fn from(failure: AdapterFailure) -> Self {
        Self {
            message: failure.message,
            hint: failure.hint,
            exit_code: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ClipOptions {
    pub(super) dry_run: bool,
    pub(super) force: Option<super::force::ForceMode>,
    pub(super) author: Option<String>,
    pub(super) html: Option<OsString>,
    pub(super) keep_intake_reason: Option<String>,
    pub(super) name: Option<String>,
    pub(super) output: Option<PathBuf>,
    pub(super) parent: String,
    pub(super) published: Option<String>,
    pub(super) ref_type: String,
    pub(super) status: String,
    pub(super) title: Option<String>,
    pub(super) tables: TablesSettings,
    /// The shared reread preflight from create's dispatch (`None` for
    /// ordinary captures). Carries the allocated `<root>__vN` stem and
    /// family defaults so the article engine never re-derives them.
    pub(super) reread: Option<super::recapture::RereadPreflight>,
    /// Create's one clock sample, the filed reading task's birth minute
    /// ([`super::create::CreateOptions::birth_minute`]).
    pub(super) birth_minute: Option<chrono::NaiveDateTime>,
    pub(super) json: bool,
    pub(super) producer: Option<crate::native::agent_producer::AgentProducer>,
    /// [`super::create::CreateOptions::relate_to`].
    pub(super) relate_to: Option<super::relate_to::RelateTo>,
}

/// Companion audio for an article capture: none, an explicit `--audio`
/// path bound against the final target, or a `--listen` episode
/// narrated with the configured listen command.
#[derive(Debug, Clone, Default)]
pub(super) enum Companion {
    #[default]
    None,
    Explicit(PathBuf),
    Listen(super::listen::ListenCommand),
}

/// Map a dedupe refusal to its outcome: clear to proceed, attach the
/// existing capture when `--listen` is set, or refuse with the
/// `--listen` attach hint otherwise.
fn check_dedupe_for_clip(
    config: &Config,
    recorded: &[RecordedSource],
    dedupe_key: &str,
    planned_target: Option<&Path>,
    force: bool,
    companion: &Companion,
) -> std::result::Result<Option<RecordedSource>, ClipError> {
    match check_dedupe(config, recorded, dedupe_key, planned_target, force) {
        Ok(()) => Ok(None),
        Err(error) => {
            if matches!(companion, Companion::Listen(_))
                && let Some(hit) = super::sources::find_refusing_hit(
                    recorded,
                    dedupe_key,
                    planned_target,
                    force,
                )
            {
                return Ok(Some(super::recapture::newest_reading_hit(
                    config, recorded, &hit,
                )));
            }
            Err(ClipError {
                message: error.message,
                hint: None,
                exit_code: None,
            })
        }
    }
}

/// Keep the workdir and report a failure that happened after the
/// listen command produced audio.
fn post_listen_install_error(
    workdir: &mut ScratchDir,
    scratch_audio: &Path,
    message: String,
    hint: String,
) -> ClipError {
    ClipError::from(super::listen::post_listen_error(
        workdir,
        scratch_audio,
        message,
        hint,
    ))
}

/// Recovery hint for a post-listen install failure: rebind the kept
/// episode explicitly through `create`, which accepts article URLs.
fn bind_hint_for_clip(cleaned: &str, scratch_audio: &Path) -> String {
    format!(
        "bind it with bob ref create {cleaned} --audio {}",
        scratch_audio.display()
    )
}

/// Attach a `--listen` episode to the capture behind a dedupe hit,
/// without running the adapter.
fn run_clip_attach(
    config: &Config,
    hit: &RecordedSource,
    companion: &Companion,
    cleaned: &str,
    dry_run: bool,
    keep_reason: Option<&str>,
    relate_to: Option<&super::relate_to::RelateTo>,
) -> std::result::Result<(), ClipError> {
    let Companion::Listen(command) = companion else {
        return Err(ClipError::new("internal: attach needs --listen"));
    };
    let attach = super::attach::attach_for_dedupe_hit(config, hit)?;
    let mut scratch = super::ScratchDir::create("attach")?;
    super::attach::run_attach(
        config,
        command,
        &attach,
        &format!("source: {cleaned}"),
        cleaned,
        dry_run,
        keep_reason,
        relate_to,
        &mut scratch,
    )?;
    Ok(())
}

/// Capture a web article through the clip adapter and install the
/// stamped PDF for `create <article URL>`. `create` already warned
/// about legacy-only hits before its fetch, so it passes
/// `legacy_warned` to keep the warning to one line.
pub(super) fn capture_article(
    config: &Config,
    raw_url: &str,
    options: &ClipOptions,
    companion: Companion,
    legacy_warned: bool,
) -> std::result::Result<(), ClipError> {
    let web_url = validate_and_clean(raw_url)?;
    if let Some(html) = &options.html
        && html != "-"
        && !Path::new(html).is_file()
    {
        return Err(ClipError::new(format!(
            "HTML input does not exist or is not a file: {}",
            Path::new(html).display()
        )));
    }

    // Dedupe against ref notes and queued intake PDFs before launching
    // anything expensive. A PDF-backed ref-note hit always refuses. An
    // xlib hit refuses unless --force can still prove the same target:
    // when the stem is only known after capture, that proof waits for
    // the final plan below. With `--listen`, a hit attaches the new
    // episode to the existing capture instead. A URL recorded only by
    // legacy notes without a Highlights PDF warns and captures a fresh
    // copy instead of refusing.
    let recorded = collect_recorded_source_urls(config)?;
    // A shared reread preflight already selected the family and allocated
    // `<root>__vN`: it skips the attach path (a reread narrates a new
    // reading instead of attaching) and the pre-capture dedupe probes.
    let rereading = options.reread.is_some();
    if !rereading
        && let Some(hit) = check_dedupe_for_clip(
            config,
            &recorded,
            &web_url.dedupe_key,
            None,
            options.force.is_some(),
            &companion,
        )?
    {
        return run_clip_attach(
            config,
            &hit,
            &companion,
            &web_url.cleaned,
            options.dry_run,
            options.keep_intake_reason.as_deref(),
            options.relate_to.as_ref(),
        );
    }
    let legacy = legacy_hits(&recorded, &web_url.dedupe_key);
    if !legacy_warned {
        warn_for_legacy_hits(&legacy);
    }

    // Fail fast when the target is already known: --output, --name, or a
    // URL slug all plan before the adapter runs. A reread skips this
    // probe: its `<root>__vN` stem is already allocated, and `-o` on a
    // captured reread was refused at preflight.
    let pre_stem = options.name.clone().or_else(|| stem_from_url(&web_url));
    let pre_identity = DefaultTargetIdentity::Url {
        keys: vec![web_url.dedupe_key.clone()],
        recorded: &recorded,
    };
    let overwrite = options.force == Some(super::force::ForceMode::Overwrite);
    // The shared preflight already refused filed families with the typed
    // reread remedy (or the typed overwrite interim message), so no
    // string-matched overwrite fallback remains here.
    let pre_plan = if rereading {
        None
    } else {
        match &options.output {
            Some(output) => Some(plan_exact_output_guarded(
                config,
                output,
                options.force.is_some(),
            )?),
            None => pre_stem
                .as_ref()
                .map(|stem| {
                    plan_default_target(
                        config,
                        std::ffi::OsStr::new(stem),
                        &options.ref_type,
                        options.force.is_some(),
                        &pre_identity,
                    )
                })
                .transpose()?,
        }
    };
    // With `--force=overwrite` an exact `--output` path names the only
    // possible replacement: refuse a free path before the adapter runs.
    if overwrite
        && options.output.is_some()
        && let Some(plan) = &pre_plan
        && !plan.target.exists()
    {
        return Err(super::force::nothing_to_overwrite(&web_url.cleaned).into());
    }
    if !rereading
        && let Some(plan) = &pre_plan
        && let Some(hit) = check_dedupe_for_clip(
            config,
            &recorded,
            &web_url.dedupe_key,
            Some(&plan.target),
            options.force.is_some(),
            &companion,
        )?
    {
        return run_clip_attach(
            config,
            &hit,
            &companion,
            &web_url.cleaned,
            options.dry_run,
            options.keep_intake_reason.as_deref(),
            options.relate_to.as_ref(),
        );
    }

    let mut workdir = ScratchDir::create("clip")
        .map_err(|error| ClipError::from(CommandError::new(error.message)))?;
    let html_path = match &options.html {
        None => None,
        Some(path) if path == "-" => {
            let replay = workdir.path().join("input.html");
            let mut stdin = String::new();
            std::io::stdin()
                .read_to_string(&mut stdin)
                .map_err(|error| {
                    ClipError::new(format!("read HTML from stdin: {error}"))
                })?;
            fs::write(&replay, stdin).map_err(|error| {
                ClipError::new(format!(
                    "write stdin HTML {}: {error}",
                    replay.display()
                ))
            })?;
            Some(replay.into_os_string())
        }
        Some(path) => Some(path.clone()),
    };
    let out_pdf = workdir.path().join("render.pdf");
    // One clock read per capture: the adapter request and fallback stem
    // stay date-only, while the marker and printed `captured:` use the
    // minute-precision stamp from the same read.
    let clock = capture_clock();
    let overrides = MetadataOverrides {
        title: options.title.clone(),
        author: options.author.clone(),
        published: options.published.clone(),
    };
    let request = CaptureRequest::new(
        web_url.cleaned.clone(),
        html_path.map(|path| path.to_string_lossy().into_owned()),
        workdir.path().to_string_lossy().into_owned(),
        out_pdf.to_string_lossy().into_owned(),
        options.dry_run,
        clock.date.clone(),
        overrides,
        options.tables.clone(),
    );

    let client = ClipAdapterClient::resolve()?;
    crate::native::style::stderr_progress_line(&format!(
        "capturing {}…",
        web_url.host
    ));
    let response = client.capture(&request)?;

    // Finalize the metadata: overrides win, then the adapter extraction.
    // A direct-PDF capture carries no article metadata, so the PDF Info
    // title (then a humanized slug) stands in.
    let is_direct_pdf = response.kind.as_deref() == Some("pdf");
    // Parent R2: skip the gate for third-party PDFs. Gate bob-rendered
    // article captures after the kind is known.
    let stripped = super::link_gate::gate_capture_pdf(
        &out_pdf,
        response.kind.as_deref(),
        &config.bob_dir,
    )
    .map_err(CommandError::new)?;
    let mut extracted_title = options.title.clone().or(response.title.clone());
    if extracted_title.is_none() && is_direct_pdf {
        let stem_hint = options
            .name
            .clone()
            .or_else(|| stem_from_url(&web_url))
            .unwrap_or_default();
        extracted_title = pdf_info_metadata(&out_pdf, &stem_hint).0;
    }
    // A reread keeps its allocated `<root>__vN` stem whatever the
    // adapter derives; ordinary captures derive the stem from `-N`,
    // the URL slug, or the extracted title.
    let stem = match &options.reread {
        Some(preflight) => preflight.plan.stem.clone(),
        None => options
            .name
            .clone()
            .or_else(|| stem_from_url(&web_url))
            .or_else(|| extracted_title.as_ref().map(|title| title_stem(title)))
            .filter(|stem| !stem.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{}_{}",
                    web_url.host.replace('.', "_"),
                    clock.date.replace('-', "")
                )
            }),
    };
    let title = extracted_title
        .or_else(|| Some(humanize_stem(&stem)))
        .filter(|title| !title.is_empty())
        .ok_or_else(|| {
            ClipError::new("could not derive a title for the capture")
        })?;
    let author = options.author.clone().or(response.author.clone());
    let published = options.published.clone().or(response.published.clone());
    // The final stem is only known after capture; the final plan re-walks
    // with it, so the marker (and its id) is composed after planning. A
    // reread instead plans its allocated stem with no suffix fallback.
    let final_identity = DefaultTargetIdentity::Url {
        keys: vec![web_url.dedupe_key.clone()],
        recorded: &recorded,
    };
    // The shared preflight already refused filed families with the typed
    // reread remedy (or the typed overwrite interim message), so no
    // string-matched overwrite fallback remains here.
    let plan = match (&options.reread, &options.output) {
        (Some(preflight), _) => super::recapture::plan_reread_target(
            config,
            &preflight.plan.stem,
            &options.ref_type,
            &final_identity,
        )
        .map_err(ClipError::from)?,
        (None, Some(output)) => {
            plan_exact_output_guarded(config, output, options.force.is_some())?
        }
        (None, None) => plan_default_target(
            config,
            std::ffi::OsStr::new(&stem),
            &options.ref_type,
            options.force.is_some(),
            &final_identity,
        )?,
    };
    // With `--force=overwrite` only an existing target keeps the old
    // replacement permission; a free target refuses instead of
    // capturing fresh.
    if overwrite && !plan.target.exists() {
        return Err(super::force::nothing_to_overwrite(&web_url.cleaned).into());
    }
    let final_stem = plan.stem.clone();
    let marker = compose_marker(
        &options.status,
        &options.parent,
        &title,
        Some(&final_stem),
        &article_marker_extras(
            &web_url.cleaned,
            &author,
            &published,
            &clock.stamp,
            options.producer.as_ref(),
        ),
    )?;
    // The fetched identity is guarded again: a reread re-resolves its
    // keys against the live index (a redirected or re-identified capture
    // that now claims another family refuses), while ordinary captures
    // keep the attach-or-refuse check. The adapter's final URL gets its
    // own redirect guard: a final URL recorded outside the selected
    // family refuses before writing.
    if let Some(preflight) = &options.reread {
        let fresh_recorded = collect_recorded_source_urls(config)?;
        let rows = super::recapture::index_rows(config);
        let mut wanted = std::collections::BTreeSet::new();
        wanted.insert(web_url.dedupe_key.clone());
        let fresh = super::recapture::preflight_for_url(
            config,
            &rows,
            &fresh_recorded,
            &wanted,
            options.name.as_deref(),
            None,
            options.force,
            &web_url.cleaned,
        )
        .map_err(ClipError::from)?;
        // A race that filed our stem (or claimed another family) refuses
        // instead of installing over it; the recheck allocates the next
        // free stem, so any difference means our plan is stale.
        if fresh.is_some_and(|next| next.plan.stem != plan.stem) {
            return Err(ClipError::new(format!(
                "reread {} is already filed; nothing written",
                plan.stem,
            )));
        }
        if let Some(final_url) = response.final_url.as_deref() {
            super::recapture::refuse_redirected_reread(
                config,
                &web_url.dedupe_key,
                final_url,
                preflight,
            )
            .map_err(ClipError::from)?;
        }
        let _ = preflight;
    } else if let Some(hit) = check_dedupe_for_clip(
        config,
        &recorded,
        &web_url.dedupe_key,
        Some(&plan.target),
        options.force.is_some(),
        &companion,
    )? {
        return run_clip_attach(
            config,
            &hit,
            &companion,
            &web_url.cleaned,
            options.dry_run,
            options.keep_intake_reason.as_deref(),
            options.relate_to.as_ref(),
        );
    }

    let listen_command = match &companion {
        Companion::Listen(command) => Some(command.clone()),
        _ => None,
    };

    // An explicit companion is planned against the final target, once
    // the stem is known, and installed with the shared sequence. A
    // listen episode is planned against it too: the library check runs
    // now, the intake byte check after the run.
    let audio = match &companion {
        Companion::None | Companion::Listen(_) => None,
        Companion::Explicit(path) => super::companion::plan_explicit_audio(
            config,
            &plan,
            options.force.is_some(),
            path,
        )?,
    };
    let listen_flow = match &listen_command {
        Some(_) => Some(
            super::listen::plan_listen_flow(&plan, &workdir, &final_stem)
                .map_err(ClipError::from)?,
        ),
        None => None,
    };
    let listen_display_audio =
        listen_flow
            .as_ref()
            .map(|flow| super::companion::AudioCopyPlan {
                source: flow.scratch_audio.clone(),
                dest: flow.dest.clone(),
                library_dest: flow.library_dest.clone(),
                origin: "--listen".to_string(),
                reused: false,
            });

    let styler = Styler::detect();
    if options.dry_run {
        if let (Some(command), Some(flow)) = (&listen_command, &listen_flow) {
            println!(
                "{}",
                super::listen::would_run_line(
                    command,
                    &super::listen::ListenValues {
                        target: web_url.cleaned.clone(),
                        pdf: out_pdf.clone(),
                        audio: flow.scratch_audio.clone(),
                        title: title.clone(),
                    },
                )
            );
        }
        print_dry_run(
            config,
            &styler,
            &web_url,
            &plan,
            options,
            &title,
            &author,
            &published,
            &clock.stamp,
            &response,
            audio.as_ref().or(listen_display_audio.as_ref()),
            &legacy,
        );
        return Ok(());
    }

    let info = PdfInfo {
        title: Some(title.clone()),
        author: author.clone(),
    };
    // With --listen the episode is produced in scratch first, then
    // installed after re-verifying the vault; anything else uses the
    // shared copy-audio/install-PDF sequence.
    let page_count = match (&listen_command, &listen_flow) {
        (Some(command), Some(flow)) => {
            let values = super::listen::ListenValues {
                target: web_url.cleaned.clone(),
                pdf: out_pdf.clone(),
                audio: flow.scratch_audio.clone(),
                title: title.clone(),
            };
            super::listen::run_listen(command, &values)
                .map_err(|error| ClipError::from(error.into_command_error()))?;
            // The vault may have changed during a long listen: re-run
            // the collision and dedupe checks before installing. Dedupe
            // must re-collect: the pre-listen list cannot see a ref note
            // the fake (or a race) wrote mid-run. A reread re-resolves
            // its keys instead: any new family (or a filed rival for our
            // stem) refuses rather than installing over it.
            if let Err(error) = super::refuse_target_collisions(
                &plan.target,
                &plan.sidecar,
                &plan.workflow,
                options.force.is_some(),
            ) {
                return Err(post_listen_install_error(
                    &mut workdir,
                    &flow.scratch_audio,
                    error.to_string(),
                    bind_hint_for_clip(&web_url.cleaned, &flow.scratch_audio),
                ));
            }
            if let Some(preflight) = &options.reread {
                let recorded_after = collect_recorded_source_urls(config)
                    .map_err(ClipError::from)?;
                let rows = super::recapture::index_rows(config);
                let mut wanted = std::collections::BTreeSet::new();
                wanted.insert(web_url.dedupe_key.clone());
                let fresh = super::recapture::preflight_for_url(
                    config,
                    &rows,
                    &recorded_after,
                    &wanted,
                    options.name.as_deref(),
                    None,
                    options.force,
                    &web_url.cleaned,
                )
                .map_err(|error| {
                    post_listen_install_error(
                        &mut workdir,
                        &flow.scratch_audio,
                        error.message.clone(),
                        bind_hint_for_clip(
                            &web_url.cleaned,
                            &flow.scratch_audio,
                        ),
                    )
                })?;
                if fresh.is_some_and(|next| next.plan.stem != plan.stem) {
                    return Err(post_listen_install_error(
                        &mut workdir,
                        &flow.scratch_audio,
                        format!(
                            "reread {} is already filed; nothing written",
                            plan.stem,
                        ),
                        bind_hint_for_clip(
                            &web_url.cleaned,
                            &flow.scratch_audio,
                        ),
                    ));
                }
                let _ = preflight;
            } else {
                let recorded_after = collect_recorded_source_urls(config)
                    .map_err(ClipError::from)?;
                if let Err(error) = check_dedupe(
                    config,
                    &recorded_after,
                    &web_url.dedupe_key,
                    Some(&plan.target),
                    options.force.is_some(),
                ) {
                    return Err(post_listen_install_error(
                        &mut workdir,
                        &flow.scratch_audio,
                        error.message.clone(),
                        bind_hint_for_clip(
                            &web_url.cleaned,
                            &flow.scratch_audio,
                        ),
                    ));
                }
            }
            // The episode installs with the stamped web PDF inside the
            // granted boundary, so a hold keeps the scratch audio with its
            // rebind hint and publishes neither.
            let session =
                super::marker_write::MarkerWriteSession::for_explicit_write()
                    .map_err(|error| {
                    post_listen_install_error(
                        &mut workdir,
                        &flow.scratch_audio,
                        error.to_string(),
                        bind_hint_for_clip(
                            &web_url.cleaned,
                            &flow.scratch_audio,
                        ),
                    )
                })?;
            match stamp_and_install_with_listen(
                &session,
                &out_pdf,
                &plan.target,
                &marker,
                &info,
                flow,
                options.force.is_some(),
                None,
            ) {
                Ok(page_count) => page_count,
                Err(error) => {
                    return Err(post_listen_install_error(
                        &mut workdir,
                        &flow.scratch_audio,
                        error.to_string(),
                        bind_hint_for_clip(
                            &web_url.cleaned,
                            &flow.scratch_audio,
                        ),
                    ));
                }
            }
        }
        _ => {
            // Companion audio installs with the stamped web PDF inside the
            // granted boundary, so a hold publishes neither.
            let session =
                super::marker_write::MarkerWriteSession::for_explicit_write()?;
            match stamp_and_install_with(
                &session,
                &out_pdf,
                &plan.target,
                &marker,
                &info,
                audio.as_ref(),
            ) {
                Ok(page_count) => page_count,
                Err(error) => {
                    return Err(ClipError::from(error));
                }
            }
        }
    };
    let report_audio = audio.as_ref().or(listen_display_audio.as_ref());
    let installed_bytes = fs::metadata(&plan.target)
        .map(|metadata| metadata.len())
        .unwrap_or(0);

    println!(
        "{} created Highlights-ready web PDF",
        styler.success_prefix(false)
    );
    if let Some(preflight) = &options.reread {
        println!("{}", preflight.plan.report_line());
        super::recapture::print_overwrite_hint(preflight);
        if report_audio.is_some_and(|audio| audio.origin == "--listen") {
            super::recapture::print_reread_audio_hint(preflight, true);
        } else if matches!(companion, Companion::None) {
            super::recapture::print_reread_audio_hint(preflight, false);
        }
    } else if let Some(line) = plan.renamed_line() {
        println!("{line}");
    }
    if let Some(line) = plan.replaced_queued_line(false) {
        println!("{line}");
    }
    println!("pdf: {}", plan.target.display());
    if let Some(audio) = report_audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    }
    println!("title: {title}");
    if let Some(author) = &author {
        println!("author: {author}");
    }
    if let Some(published) = &published {
        println!("published: {published}");
    }
    println!("captured: {}", clock.stamp);
    println!("source_url: {}", web_url.cleaned);
    println!("status: {}", options.status);
    println!("parent: {}", options.parent);
    println!("id: {final_stem}");
    println!("capture: {}", describe_capture(&response));
    println!(
        "pages: {page_count} · images: {}/{} · size: {} · fidelity: {}",
        response.images.kept,
        response.images.total,
        format_bytes(installed_bytes),
        response.fidelity.status.as_deref().unwrap_or("unknown"),
    );
    super::table_layout::emit_value(response.tables.as_ref(), &styler);
    // The converted source view is stored write-once with its catalog on
    // every branch (plain, companion audio, listen episode, reread): the
    // verified pointer rides intake, and a queued (`-k`) birth adopts it
    // by PDF digest when `bob ref scan` files the note.
    let source_pointer = super::web_source::persist_article_store(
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
            .unwrap_or_else(|| web_url.cleaned.clone()),
        &stripped,
    );
    super::create::finish_create_intake(
        config,
        &plan,
        options.keep_intake_reason.as_deref(),
        source_pointer.as_deref(),
        // The web-article engine never births books: create refuses the
        // book flags on the article route before reaching this engine.
        None,
        options.birth_minute,
        options.relate_to.as_ref(),
    )
    .map_err(ClipError::from)?;
    print_warnings(&styler, &response.warnings);
    Ok(())
}

/// Replace a filed web-article member in place through the staged
/// overwrite transaction. Eligibility was proven before the adapter ran,
/// so annotated targets never reach the network; the adapter's final URL
/// is validated against the selected family before publication, and the
/// executor's locked recheck still applies after long renders. Saved-HTML
/// (`-H`) shares these semantics.
#[allow(clippy::too_many_arguments)]
pub(super) fn capture_article_overwrite(
    config: &Config,
    url: &WebUrl,
    options: &ClipOptions,
    companion: Companion,
    selection: &super::recapture::OverwriteSelection,
    mut request: super::overwrite::OverwriteRequest,
    plan: super::overwrite::OverwritePreflight,
    replacing: bool,
    explicit_status: Option<&str>,
) -> std::result::Result<(), ClipError> {
    if options.dry_run {
        super::overwrite::local::print_dry_run(
            &plan,
            &plan.title,
            replacing,
            explicit_status,
            options.json,
            None,
        );
        return Ok(());
    }
    let mut workdir = ScratchDir::create("clip-overwrite")
        .map_err(|error| ClipError::from(CommandError::new(error.message)))?;
    let html_path = match &options.html {
        None => None,
        Some(path) if path == "-" => {
            let replay = workdir.path().join("input.html");
            let mut stdin = String::new();
            std::io::stdin()
                .read_to_string(&mut stdin)
                .map_err(|error| {
                    ClipError::new(format!("read HTML from stdin: {error}"))
                })?;
            fs::write(&replay, stdin).map_err(|error| {
                ClipError::new(format!(
                    "write stdin HTML {}: {error}",
                    replay.display()
                ))
            })?;
            Some(replay.into_os_string())
        }
        Some(path) => Some(path.clone()),
    };
    let out_pdf = workdir.path().join("render.pdf");
    let clock = capture_clock();
    let overrides = MetadataOverrides {
        title: options.title.clone(),
        author: options.author.clone(),
        published: options.published.clone(),
    };
    let adapter_request = CaptureRequest::new(
        url.cleaned.clone(),
        html_path.map(|path| path.to_string_lossy().into_owned()),
        workdir.path().to_string_lossy().into_owned(),
        out_pdf.to_string_lossy().into_owned(),
        options.dry_run,
        clock.date.clone(),
        overrides,
        options.tables.clone(),
    );
    let client = ClipAdapterClient::resolve()?;
    crate::native::style::stderr_progress_line(&format!(
        "capturing {}…",
        url.host
    ));
    let response = client.capture(&adapter_request)?;
    let stripped = super::link_gate::gate_capture_pdf(
        &out_pdf,
        response.kind.as_deref(),
        &config.bob_dir,
    )
    .map_err(CommandError::new)?;
    // The fetched identity is guarded before publication: a redirect that
    // now claims another family refuses instead of retargeting the
    // overwrite.
    if let Some(final_url) = response.final_url.as_deref() {
        super::recapture::refuse_redirected_overwrite(
            config,
            &url.dedupe_key,
            final_url,
            selection,
        )
        .map_err(ClipError::from)?;
    }
    let stem = plan.member.stem.clone();
    let title = options
        .title
        .clone()
        .filter(|title| !title.is_empty())
        .or(response.title.clone())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| humanize_stem(&stem));
    let author = options.author.clone().or(response.author.clone());
    let published = options.published.clone().or(response.published.clone());
    let existing_status = super::overwrite::local::marker_from_pdf(
        &config.bob_dir.join(&plan.pdf_path),
    )
    .ok()
    .map(|marker| marker.status);
    let status = super::overwrite::local::stamp_status(
        &plan,
        explicit_status,
        existing_status.as_deref(),
    );
    // `keep_user_fields = keep`: carry the old aliases, topics, and
    // research into the replacement marker whenever the new capture does
    // not supply them.
    let mut carried: Vec<(&str, MarkerValue)> = plan
        .user_fields
        .iter()
        .map(|(key, value)| (key.as_str(), value.clone()))
        .collect();
    let mut marker_extras = article_marker_extras(
        &url.cleaned,
        &author,
        &published,
        &clock.stamp,
        options.producer.as_ref(),
    );
    marker_extras.append(&mut carried);
    let marker = compose_marker(
        &status,
        &options.parent,
        &title,
        Some(&stem),
        &marker_extras,
    )?;
    let info = PdfInfo {
        title: Some(title.clone()),
        author: author.clone(),
    };
    let (staged_pdf, _) = super::pdf_target::stamp_pdf_to_scratch(
        &out_pdf, &workdir, &marker, &info,
    )
    .map_err(ClipError::from)?;
    let origin = response
        .final_url
        .clone()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| url.cleaned.clone());
    let (plan, source_store) = super::create::stage_web_overwrite_store(
        config,
        selection,
        &mut request,
        plan,
        workdir.path(),
        &staged_pdf,
        &out_pdf,
        response.source_html.as_deref(),
        response.code_anchors.as_deref(),
        origin,
        super::web_source::WEB_ARTICLE_ROUTE,
        &stripped,
    )
    .map_err(ClipError::from)?;
    let audio = stage_article_overwrite_audio(
        &request,
        &companion,
        &workdir,
        &stem,
        &url.cleaned,
        &out_pdf,
        &title,
    )?;
    // A finished narration survives every later failure: marker
    // extraction and execution run under the preservation path so a
    // corrupt stage or failed transaction keeps the episode.
    let listen_audio = (matches!(companion, Companion::Listen(_))
        && audio.is_some())
    .then(|| audio.as_ref().map(|staged| staged.private_path.clone()))
    .flatten();
    let staged_path = staged_pdf.clone();
    let result = (|| -> std::result::Result<
        super::overwrite::execute::OverwriteResult,
        ClipError,
    > {
        let final_marker =
            super::overwrite::local::marker_from_pdf(&staged_path)
                .map_err(ClipError::from)?;
        super::overwrite::execute::execute(
            config,
            &plan,
            &request,
            super::overwrite::execute::StagedOverwrite {
                private_pdf: staged_path,
                audio,
                marker: final_marker,
                source_store,
            },
        )
        .map_err(ClipError::from)
    })();
    let result = match (result, listen_audio) {
        (Err(error), Some(kept)) => {
            return Err(ClipError::from(super::listen::post_listen_error(
                &mut workdir,
                &kept,
                error.message,
                format!(
                    "bind it with bob ref create {} -f overwrite --audio {}",
                    url.cleaned,
                    kept.display()
                ),
            )));
        }
        (result, _) => result?,
    };
    if let Some(wanted) = &options.relate_to {
        wanted.warn_task_exists();
    }
    super::overwrite::local::print_success(
        &plan,
        &result,
        &title,
        replacing
            .then_some(
                request
                    .replacement_audio_path
                    .as_deref()
                    .or(plan.audio_path.as_deref()),
            )
            .flatten(),
        super::overwrite::local::kept_closed_task(&plan, explicit_status),
    );
    super::table_layout::emit_value(
        response.tables.as_ref(),
        &Styler::detect(),
    );
    Ok(())
}

/// Stage replacement audio for an article overwrite: a `--listen` episode
/// rendered into private scratch, or an explicit `--audio` file copied
/// there. `None` preserves the existing companion.
fn stage_article_overwrite_audio(
    request: &super::overwrite::OverwriteRequest,
    companion: &Companion,
    workdir: &ScratchDir,
    stem: &str,
    cleaned: &str,
    out_pdf: &Path,
    title: &str,
) -> std::result::Result<
    Option<super::overwrite::execute::StagedAudio>,
    ClipError,
> {
    let Some(destination) = request.replacement_audio_path.clone() else {
        return Ok(None);
    };
    match companion {
        Companion::Listen(command) => {
            let private = workdir.path().join(format!("{stem}.mp3"));
            let values = super::listen::ListenValues {
                target: cleaned.to_string(),
                pdf: out_pdf.to_path_buf(),
                audio: private.clone(),
                title: title.to_string(),
            };
            super::listen::run_listen(command, &values)
                .map_err(|error| ClipError::from(error.into_command_error()))?;
            Ok(Some(super::overwrite::execute::StagedAudio {
                private_path: private,
                destination,
            }))
        }
        Companion::Explicit(path) => {
            let ext = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("mp3")
                .to_ascii_lowercase();
            let private = workdir.path().join(format!("audio.{ext}"));
            fs::copy(path, &private).map_err(|error| {
                ClipError::new(format!(
                    "stage replacement audio {}: {error}",
                    path.display()
                ))
            })?;
            Ok(Some(super::overwrite::execute::StagedAudio {
                private_path: private,
                destination,
            }))
        }
        Companion::None => Ok(None),
    }
}

/// Plan an exact `--output` target, refusing library destinations outright:
/// clip never overwrites an archived library PDF, even with `--force`.
fn plan_exact_output_guarded(
    config: &Config,
    output: &Path,
    force: bool,
) -> std::result::Result<TargetPlan, ClipError> {
    let plan = plan_exact_output(config, output, force)?;
    if matches!(plan.workflow, TargetWorkflow::Library) {
        return Err(ClipError::new(format!(
            "refusing to write {} because it is inside the Highlights library; clip only writes intake or explicit non-library paths",
            plan.target.display()
        )));
    }
    super::stamp::ensure_reference_id_available(config, &plan.stem)?;
    Ok(plan)
}

/// One-line `capture:` summary for the success and dry-run reports.
fn describe_capture(response: &CaptureSuccess) -> String {
    let browser = response
        .capture
        .browser
        .as_deref()
        .unwrap_or("unknown browser");
    let version = response
        .capture
        .browser_version
        .as_deref()
        .map(|version| format!(" {version}"))
        .unwrap_or_default();
    let mode = response
        .capture
        .mode
        .as_deref()
        .map(mode_label)
        .unwrap_or("unknown mode");
    let mut summary = format!("{browser}{version} · {mode}");
    if response.capture.retried_after_challenge {
        summary.push_str(" after a headless bot challenge");
    }
    summary
}

fn mode_label(mode: &str) -> &str {
    match mode {
        "headless" => "headless",
        "headed-xvfb" => "headed (Xvfb)",
        "headed-display" => "headed (display)",
        "headed-macos" => "headed (macOS)",
        "html-file" => "HTML file",
        "direct-pdf" => "direct PDF",
        _ => mode,
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} B")
    }
}

fn article_marker_extras(
    source_url: &str,
    author: &Option<String>,
    published: &Option<String>,
    captured: &str,
    producer: Option<&crate::native::agent_producer::AgentProducer>,
) -> Vec<(&'static str, MarkerValue)> {
    let mut extras = vec![
        ("source_url", MarkerValue::String(source_url.to_string())),
        (
            "author",
            MarkerValue::String(author.clone().unwrap_or_default()),
        ),
        (
            "published",
            MarkerValue::String(published.clone().unwrap_or_default()),
        ),
        ("captured", MarkerValue::String(captured.to_string())),
    ];
    super::push_producer_extras(&mut extras, producer);
    extras
}

fn field_source(
    override_value: &Option<String>,
    response: &CaptureSuccess,
    field: &str,
    fallback: &str,
) -> String {
    if override_value.is_some() {
        return "override".to_string();
    }
    if let Some(source) = response.metadata_sources.get(field) {
        return source.clone();
    }
    fallback.to_string()
}

#[allow(clippy::too_many_arguments)]
fn print_dry_run(
    config: &Config,
    styler: &Styler,
    web_url: &WebUrl,
    plan: &TargetPlan,
    options: &ClipOptions,
    title: &str,
    author: &Option<String>,
    published: &Option<String>,
    captured: &str,
    response: &CaptureSuccess,
    audio: Option<&super::companion::AudioCopyPlan>,
    legacy: &[RecordedSource],
) {
    let relate_to = super::relate_to::Preview::for_create(
        config,
        options.relate_to.as_ref(),
        &plan.workflow,
        options.keep_intake_reason.as_deref(),
        false,
    );
    if super::create::emit_attributed_json_dry_run(
        options.json,
        options.producer.as_ref(),
        relate_to.as_ref(),
    ) {
        return;
    }
    println!(
        "{} would create Highlights-ready web PDF",
        styler.success_prefix(true)
    );
    println!("source_url: {}", web_url.cleaned);
    if let Some(preflight) = &options.reread {
        println!("{}", preflight.plan.report_line());
        super::recapture::print_overwrite_hint(preflight);
        if audio.is_some_and(|audio| audio.origin == "--listen") {
            super::recapture::print_reread_audio_hint(preflight, true);
        } else if audio.is_none() {
            super::recapture::print_reread_audio_hint(preflight, false);
        }
    } else if let Some(line) = plan.renamed_line() {
        println!("{line}");
    }
    if let Some(line) = plan.replaced_queued_line(true) {
        println!("{line}");
    }
    println!("pdf: {}", plan.target.display());
    if let Some(audio) = audio {
        println!("audio: {} (from {})", audio.dest.display(), audio.origin);
    }
    println!("sidecar_guard: {}", plan.sidecar.display());
    match &plan.workflow {
        TargetWorkflow::Intake {
            library_destination,
        } => println!("library_destination: {}", library_destination.display()),
        _ => println!("library_destination: n/a (external target)"),
    }
    println!(
        "title: {title} ({})",
        field_source(&options.title, response, "title", "adapter")
    );
    if let Some(author) = author {
        println!(
            "author: {author} ({})",
            field_source(&options.author, response, "author", "adapter")
        );
    }
    if let Some(published) = published {
        println!(
            "published: {published} ({})",
            field_source(&options.published, response, "published", "adapter")
        );
    }
    super::create::print_producer_lines(options.producer.as_ref());
    super::relate_to::print_preview(relate_to.as_ref());
    println!("captured: {captured}");
    println!("status: {}", options.status);
    println!("parent: {}", options.parent);
    println!("capture: {}", describe_capture(response));
    println!(
        "fidelity: {} ({}/{} words, {}/{} images, {}/{} code blocks)",
        response.fidelity.status.as_deref().unwrap_or("unknown"),
        response.fidelity.kept_words,
        response.fidelity.page_words,
        response.images.kept,
        response.images.total,
        response.fidelity.kept_code_blocks,
        response.fidelity.page_code_blocks,
    );
    super::table_layout::emit_value(response.tables.as_ref(), styler);
    print_warnings(styler, &response.warnings);
    for hit in legacy {
        println!(
            "legacy: {} (superseded by this capture)",
            hit.path.display()
        );
    }
    let marker = compose_marker(
        &options.status,
        &options.parent,
        title,
        Some(plan.stem.as_str()),
        &article_marker_extras(
            &web_url.cleaned,
            author,
            published,
            captured,
            options.producer.as_ref(),
        ),
    );
    println!("marker:");
    match marker {
        Ok(marker) => print!("{marker}"),
        Err(error) => println!("(unavailable: {error})"),
    }
    super::create::print_create_intake_preview(
        config,
        plan,
        options.keep_intake_reason.as_deref(),
    );
    println!("writes: none");
}

fn print_warnings(styler: &Styler, warnings: &[String]) {
    for warning in warnings {
        println!("{}: {warning}", styler.warning_prefix());
    }
}

/// Exercise the render path that discovery alone cannot verify.
fn doctor_diagram_probe() -> std::result::Result<(), String> {
    const SOURCE: &str = "flowchart LR\n  A --> B\n";
    // Lowercase SHA-1 of SOURCE, matching the diagrams protocol's item identity.
    const ID: &str = "50169b25a165cafa17870d208004ec9fc6eacba8";
    const TIMEOUT_SECS: u64 = 60;
    let scratch =
        ScratchDir::create("doctor-diagram").map_err(|error| error.message)?;
    let request = DiagramsRequest::new(
        scratch.path().to_string_lossy().into_owned(),
        vec![DiagramItem {
            id: ID.into(),
            source: SOURCE.into(),
            kind: DiagramKind::Mermaid,
        }],
    );
    let rendered = ClipAdapterClient::resolve_with_timeout(TIMEOUT_SECS)
        .and_then(|client| client.diagrams(&request))
        .map_err(|error| error.message)?;
    let result = rendered
        .results
        .iter()
        .find(|result| result.id == ID)
        .ok_or_else(|| "adapter returned no test diagram".to_string())?;
    if !result.ok {
        return Err(result
            .error
            .clone()
            .unwrap_or_else(|| "render failed".into()));
    }
    if !result
        .pdf
        .as_deref()
        .is_some_and(|pdf| Path::new(pdf).is_file())
    {
        return Err("rendered PDF missing".into());
    }
    Ok(())
}

/// Non-fatal `doctor` rows for the web-clip chain, printed after the pandoc
/// row. Missing pieces warn; they never fail the vault doctor.
pub(super) fn append_web_clip_doctor_rows(warnings: &mut Vec<String>) {
    let diagrams_enabled = super::diagrams::enabled();
    if !diagrams_enabled {
        println!("mermaid: off (BOB_HIGHLIGHTS_DIAGRAMS=off)");
    }
    match crate::native::env::resolve_uv() {
        Some((path, outside_path)) => {
            let marker = if outside_path { " (outside PATH)" } else { "" };
            println!("web clip uv: available ({}{marker})", path.display());
        }
        None => {
            println!("web clip uv: warn (uv not found on PATH)");
            warnings.push(
                "uv not found on PATH; bob ref create cannot run its capture adapter"
                    .to_string(),
            );
        }
    }
    match ClipAdapterClient::resolve_with_timeout(PING_TIMEOUT_SECS)
        .and_then(|client| client.ping())
    {
        Ok(ping) => {
            println!(
                "web clip adapter: ok (playwright {}, defuddle {})",
                ping.playwright.as_deref().unwrap_or("unknown"),
                ping.defuddle.as_deref().unwrap_or("unknown"),
            );
            if diagrams_enabled {
                match ping.browser.as_ref() {
                    None => {
                        println!(
                            "mermaid: warn (no browser; diagrams print as source)"
                        );
                        warnings.push(
                            "no browser available; Mermaid diagrams print as source"
                                .to_string(),
                        );
                    }
                    Some(browser) => match ping.mermaid.as_deref() {
                        Some(version) => match doctor_diagram_probe() {
                            Ok(()) => println!(
                                "mermaid: ok (bundled {version} · chrome {} · test render ok)",
                                browser.version.as_deref().unwrap_or("unknown"),
                            ),
                            Err(reason) => {
                                let reason = super::diagrams::compact_error(&reason);
                                println!("mermaid: warn (test render failed: {reason}; diagrams print as source)");
                                warnings.push(format!("Mermaid test render failed: {reason}; diagrams print as source"));
                            }
                        },
                        None => {
                            println!(
                                "mermaid: warn (adapter ping failed; diagrams print as source)"
                            );
                            warnings.push(
                                "adapter ping did not report Mermaid; diagrams print as source"
                                    .to_string(),
                            );
                        }
                    },
                }
            }
            match ping.browser {
                Some(browser) => {
                    println!(
                        "web clip browser: {} {} ({})",
                        browser.kind.as_deref().unwrap_or("browser"),
                        browser.version.as_deref().unwrap_or("unknown"),
                        browser.path.as_deref().unwrap_or("unknown"),
                    );
                }
                None => {
                    println!(
                        "web clip browser: warn (no usable browser reported)"
                    );
                    warnings.push(
                        "web clip adapter reports no usable browser; install Google Chrome or set BOB_CHROME=/path/to/chrome"
                            .to_string(),
                    );
                }
            }
            match ping.headed.as_deref() {
                Some("xvfb") => {
                    let path = find_on_path("Xvfb")
                        .or_else(|| find_on_path("xvfb-run"))
                        .map(|path| format!(" ({})", path.display()))
                        .unwrap_or_default();
                    println!("web clip headed fallback: xvfb{path}");
                }
                Some("display") => {
                    println!("web clip headed fallback: display");
                }
                Some("macos") => {
                    println!("web clip headed fallback: macos");
                }
                Some(other) => {
                    println!("web clip headed fallback: {other}");
                }
                None => {
                    println!(
                        "web clip headed fallback: warn (unavailable; bot-protected sites will fail closed)"
                    );
                    warnings.push(
                        "no headed-browser fallback; bot-protected sites will fail closed"
                            .to_string(),
                    );
                }
            }
        }
        Err(error) => {
            let short = error
                .message
                .lines()
                .next()
                .unwrap_or("unknown error")
                .to_string();
            println!("web clip adapter: warn ({short})");
            warnings.push(format!("web clip adapter ping failed: {short}"));
            if diagrams_enabled {
                println!(
                    "mermaid: warn (adapter ping failed; diagrams print as source)"
                );
                warnings.push(
                    "Mermaid adapter ping failed; diagrams print as source"
                        .to_string(),
                );
            }
            println!("web clip browser: warn (unknown: adapter ping failed)");
            println!(
                "web clip headed fallback: warn (unknown: adapter ping failed)"
            );
        }
    }
}
