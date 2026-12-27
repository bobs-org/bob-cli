//! The YouTube video route behind `bob ref create <YouTube video>`.
//!
//! It mirrors the Spotify podcast and Audible book routes: the shared
//! recapture preflight already resolved duplicates, rereads, and
//! overwrites against the canonical `https://www.youtube.com/watch?v=<ID>`
//! identity before any network work. This route fetches the metadata
//! ladder and poster into scratch, renders the Short Poster or Long-Form
//! Dossier offline through the clip adapter's `render` op, stamps and
//! installs the PDF, and writes `source.md`, `code.json`, and `video.json`
//! write-once before intake files the note.

use super::super::youtube::dossier::{
    self, Dossier, RenderedDossier, VideoOverrides,
};
use super::super::youtube::YouTubeVideo;
use super::*;

/// How reports name the source kind: `source: <url> (YouTube video)`.
const SOURCE_KIND: &str = "YouTube video";
const ROUTE: &str = "youtube_video";

/// Route `url` here when it names one supported YouTube video.
pub(super) fn youtube_video(target_raw: &str) -> Option<YouTubeVideo> {
    super::super::youtube::YouTubeLink::parse(target_raw)?
        .video()
        .cloned()
}

pub(super) fn create_youtube_route(
    config: &Config,
    video: YouTubeVideo,
    url: super::super::clip_url::WebUrl,
    scratch: &mut super::super::ScratchDir,
    options: &CreateOptions,
    recorded: &[sources_mod::RecordedSource],
) -> Result<()> {
    if let Some(selection) = options.overwrite().cloned() {
        return overwrite_youtube(
            config, video, url, scratch, options, &selection,
        );
    }
    let tables = tables_settings()?;
    let ref_type =
        default_ref_type_for_kind("video", options.ref_type.as_deref())?;
    super::refuse_unsupported_book_birth("video", options)?;
    let name = options
        .name
        .as_deref()
        .map(super::super::clip_url::validate_name)
        .transpose()?;
    if let Some(warning) = &video.warning {
        eprintln!("warning: {warning}");
    }
    let clock = super::super::note::capture_clock();
    let dossier = prepare_dossier(&video, options, &clock.date, scratch)?;
    let key = dossier.canonical_url();
    let mut keys = vec![key.clone()];
    if url.dedupe_key != key {
        keys.push(url.dedupe_key.clone());
    }
    let identity = DefaultTargetIdentity::Url {
        keys: keys.clone(),
        recorded,
    };
    let target_plan = match options.reread() {
        Some(preflight) => super::super::recapture::plan_reread_target(
            config,
            &preflight.plan.stem,
            &ref_type,
            &identity,
        )?,
        None => plan_target_for(
            config,
            &name.unwrap_or_else(|| dossier.stem()),
            &ref_type,
            options.output.as_ref(),
            options.force,
            true,
            &identity,
            &url.cleaned,
        )?,
    };
    let final_stem = target_plan.stem.clone();
    match options.reread() {
        None => check_dedupe_with_listen_hint(
            config,
            recorded,
            &key,
            Some(&target_plan.target),
            options.force.is_some(),
        )?,
        Some(preflight) => {
            let fresh_recorded = sources_mod::collect_recorded_source_urls(
                config,
            )
            .map_err(|error| CommandError::new(error.message.clone()))?;
            let rows = super::super::recapture::index_rows(config);
            let wanted: std::collections::BTreeSet<String> =
                keys.iter().cloned().collect();
            let fresh = super::super::recapture::preflight_for_url(
                config,
                &rows,
                &fresh_recorded,
                &wanted,
                options.name.as_deref(),
                None,
                options.force,
                &url.cleaned,
            )?;
            if fresh.is_some_and(|next| next.plan.stem != target_plan.stem) {
                return Err(CommandError::new(format!(
                    "reread {} is already filed; nothing written",
                    target_plan.stem,
                )));
            }
            super::super::recapture::refuse_redirected_reread(
                config,
                &key,
                &dossier.canonical_url(),
                preflight,
            )?;
        }
    }
    let audio = plan_pdf_audio(config, &target_plan, options, None)?;
    let mut fields = marker_fields(&dossier);
    super::super::push_producer_extras(&mut fields, options.producer.as_ref());
    fields.push((FIELD_CAPTURED, MarkerValue::String(clock.stamp.clone())));
    let marker = compose_marker(
        &options.status,
        &options.parent,
        &dossier.metadata.title,
        Some(&final_stem),
        &fields,
    )?;
    let styler = Styler::detect();
    if options.dry_run {
        let legacy = legacy_hits(recorded, &keys);
        print_dry_run(
            config,
            &styler,
            &dossier,
            &target_plan,
            audio.as_ref(),
            &clock.stamp,
            &final_stem,
            &marker,
            options,
            &legacy,
        );
        return Ok(());
    }
    let rendered = render_dossier(&dossier, tables)?;
    let stripped = super::super::link_gate::gate_rendered_pdf(
        &rendered.pdf,
        &config.bob_dir,
    )
    .map_err(CommandError::new)?;
    let info = PdfInfo {
        title: Some(dossier.metadata.title.clone()),
        author: dossier.pdf_author(),
    };
    let (stamped, page_count) = pdf_target_mod::stamp_pdf_to_scratch(
        &rendered.pdf,
        scratch,
        &marker,
        &info,
    )?;
    let installed = pdf_target_mod::install_stamped_pdf(
        &stamped,
        &target_plan.target,
        audio.as_ref(),
        page_count,
    )?;
    let bytes = fs::metadata(&target_plan.target)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    println!(
        "{} created Highlights-ready video PDF",
        styler.success_prefix(false)
    );
    println!("source: {} ({SOURCE_KIND})", dossier.canonical_url());
    print_reread_or_renamed(&target_plan, options);
    println!("pdf: {}", target_plan.target.display());
    match &audio {
        Some(audio) => {
            println!("audio: {} (from {})", audio.dest.display(), audio.origin)
        }
        None => println!("audio: none"),
    }
    println!("title: {}", dossier.metadata.title);
    if let Some(author) = &dossier.metadata.channel {
        println!("author: {author}");
    }
    if let Some(published) = &dossier.metadata.published {
        println!("published: {published}");
    }
    if let Some(duration) = dossier.duration_display() {
        println!("duration: {duration}");
    }
    println!("format: {}", dossier.metadata.video_format.as_str());
    if let Some(seconds) = dossier.metadata.shared_at_seconds {
        println!(
            "moment: {}",
            super::super::youtube::moment_markdown_link(
                &dossier.metadata.video_id,
                seconds
            )
        );
    }
    println!("captured: {}", clock.stamp);
    println!("status: {}", options.status);
    print_parent_line(options);
    println!("id: {final_stem}");
    println!("capture: {}", dossier.capture_summary());
    println!(
        "pages: {installed} · size: {}",
        super::super::clip::format_bytes(bytes)
    );
    let snapshot = dossier.video_snapshot();
    let source_pointer = super::super::web_source::persist_video_store(
        config,
        &target_plan,
        &rendered.pdf,
        &target_plan.target,
        rendered.source_html.as_deref(),
        rendered.code_anchors.as_deref(),
        dossier.canonical_url(),
        &snapshot,
        &stripped,
    );
    finish_create_intake(
        config,
        &target_plan,
        options.keep_intake_reason.as_deref(),
        source_pointer.as_deref(),
        options.book_birth.as_ref(),
        options.birth_minute,
        options.relate_to.as_ref(),
    )?;
    print_adapter_warnings(&styler, &rendered);
    Ok(())
}

/// Replace a filed video reading in place.
fn overwrite_youtube(
    config: &Config,
    video: YouTubeVideo,
    url: super::super::clip_url::WebUrl,
    scratch: &mut super::super::ScratchDir,
    options: &CreateOptions,
    selection: &OverwriteSelection,
) -> Result<()> {
    let (plan, mut request, replacing) =
        prepare_web_overwrite(config, options, selection)?;
    if options.dry_run {
        super::super::overwrite::local::print_dry_run(
            &plan,
            &plan.title,
            replacing,
            options.explicit_status.as_deref(),
            options.json,
            None,
        );
        return Ok(());
    }
    if let Some(warning) = &video.warning {
        eprintln!("warning: {warning}");
    }
    let tables = tables_settings()?;
    let clock = super::super::note::capture_clock();
    let dossier = prepare_dossier(&video, options, &clock.date, scratch)?;
    let key = dossier.canonical_url();
    super::super::recapture::refuse_redirected_overwrite(
        config,
        &key,
        &dossier.canonical_url(),
        selection,
    )?;
    let rendered = render_dossier(&dossier, tables)?;
    let stripped = super::super::link_gate::gate_rendered_pdf(
        &rendered.pdf,
        &config.bob_dir,
    )
    .map_err(CommandError::new)?;
    let title = dossier.metadata.title.clone();
    let info = PdfInfo {
        title: Some(title.clone()),
        author: dossier.pdf_author(),
    };
    let stamped = stamp_overwrite_source(
        config,
        &plan,
        options,
        &rendered.pdf,
        scratch,
        &title,
        marker_fields(&dossier),
        &info,
    )?;
    let snapshot = dossier.video_snapshot();
    let (plan, source_store) = stage_web_overwrite_store_with_video(
        config,
        selection,
        &mut request,
        plan,
        scratch.path(),
        &stamped,
        &rendered.pdf,
        rendered.source_html.as_deref(),
        rendered.code_anchors.as_deref(),
        dossier.canonical_url(),
        ROUTE,
        &snapshot,
        &stripped,
    )?;
    let audio = stage_overwrite_audio(
        options,
        &plan,
        &request,
        scratch,
        None,
        &url.cleaned,
        &stamped,
        &title,
    )?;
    finish_local_overwrite(
        config,
        options,
        &plan,
        &request,
        stamped,
        audio,
        &title,
        replacing,
        scratch,
        &url.cleaned,
        source_store,
    )?;
    print_adapter_warnings(&Styler::detect(), &rendered);
    Ok(())
}

fn prepare_dossier(
    video: &YouTubeVideo,
    options: &CreateOptions,
    captured: &str,
    scratch: &super::super::ScratchDir,
) -> Result<Dossier> {
    let overrides = VideoOverrides {
        title: options.title.clone(),
        author: options.author.clone(),
        published: options.published.clone(),
    };
    let (enrich_auto, api_key) = super::youtube_settings()?;
    let dossier = dossier::prepare_with_overrides_and_oembed(
        &video.id,
        video.input_form,
        video.shared_at_seconds,
        enrich_auto,
        api_key.as_deref(),
        &overrides,
        captured,
        scratch.path(),
        Some(&fetch_progress),
        None,
    )
    .map_err(|error| CommandError::new(error.render()))?;
    for warning in &dossier.warnings {
        eprintln!("warning: {warning}");
    }
    Ok(dossier)
}

fn render_dossier(
    dossier: &Dossier,
    tables: super::super::clip_adapter::TablesSettings,
) -> Result<RenderedDossier> {
    crate::native::style::stderr_progress_line("rendering video dossier…");
    dossier
        .render(tables)
        .map_err(|error| CommandError::new(error.render()))
}

/// The marker fields every YouTube video reading carries (besides `captured`).
pub(crate) fn marker_fields(
    dossier: &Dossier,
) -> Vec<(&'static str, MarkerValue)> {
    let mut fields =
        vec![("source_url", MarkerValue::String(dossier.canonical_url()))];
    if let Some(author) = &dossier.metadata.channel {
        fields.push(("author", MarkerValue::String(author.clone())));
    }
    if let Some(published) = &dossier.metadata.published {
        fields.push(("published", MarkerValue::String(published.clone())));
    }
    if let Some(duration) = dossier.metadata.duration_seconds {
        fields.push((
            "duration_seconds",
            MarkerValue::Number(duration.to_string()),
        ));
    }
    fields.push((
        "video_format",
        MarkerValue::String(dossier.metadata.video_format.as_str().to_string()),
    ));
    if let Some(shared_at) = dossier.metadata.shared_at_seconds {
        fields.push((
            "shared_at_seconds",
            MarkerValue::Number(shared_at.to_string()),
        ));
    }
    fields
}

fn legacy_hits(
    recorded: &[sources_mod::RecordedSource],
    keys: &[String],
) -> Vec<sources_mod::RecordedSource> {
    let mut legacy = Vec::new();
    for key in keys {
        for hit in sources_mod::legacy_hits(recorded, key) {
            if !legacy.iter().any(|known: &sources_mod::RecordedSource| {
                known.path == hit.path
            }) {
                legacy.push(hit);
            }
        }
    }
    legacy
}

fn print_adapter_warnings(styler: &Styler, rendered: &RenderedDossier) {
    for warning in &rendered.warnings {
        eprintln!("{}: {warning}", styler.warning_prefix());
    }
}

#[allow(clippy::too_many_arguments)]
fn print_dry_run(
    config: &Config,
    styler: &Styler,
    dossier: &Dossier,
    target_plan: &TargetPlan,
    audio: Option<&AudioCopyPlan>,
    captured: &str,
    id: &str,
    marker: &str,
    options: &CreateOptions,
    legacy: &[sources_mod::RecordedSource],
) {
    let relate_to = Preview::for_create(
        config,
        options.relate_to.as_ref(),
        &target_plan.workflow,
        options.keep_intake_reason.as_deref(),
        false,
    );
    if super::emit_attributed_json_dry_run(
        options.json,
        options.producer.as_ref(),
        relate_to.as_ref(),
    ) {
        return;
    }
    println!(
        "{} would create Highlights-ready video PDF",
        styler.success_prefix(true)
    );
    println!("source: {} ({SOURCE_KIND})", dossier.canonical_url());
    print_reread_or_renamed(target_plan, options);
    println!("pdf: {}", target_plan.target.display());
    match audio {
        Some(audio) => {
            println!("audio: {} (from {})", audio.dest.display(), audio.origin)
        }
        None => println!("audio: none"),
    }
    println!("sidecar_guard: {}", target_plan.sidecar.display());
    match &target_plan.workflow {
        TargetWorkflow::Intake {
            library_destination,
        } => println!("library_destination: {}", library_destination.display()),
        _ => println!("library_destination: n/a (external target)"),
    }
    println!(
        "title: {} ({})",
        dossier.metadata.title, dossier.metadata.metadata_tier
    );
    let byline: Vec<String> = [
        dossier
            .metadata
            .channel
            .as_ref()
            .map(|author| format!("author: {author}")),
        dossier
            .metadata
            .published
            .as_ref()
            .map(|published| format!("published: {published}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !byline.is_empty() {
        println!("{}", byline.join(" · "));
    }
    print_producer_lines(options.producer.as_ref());
    print_preview(relate_to.as_ref());
    println!(
        "duration: {} · format: {} · chapters: {} · cover: {}",
        dossier
            .duration_display()
            .unwrap_or_else(|| "unknown".to_string()),
        dossier.metadata.video_format.as_str(),
        dossier.chapter_count(),
        if dossier.has_poster() { "yes" } else { "no" },
    );
    if let Some(seconds) = dossier.metadata.shared_at_seconds {
        println!(
            "moment: {}",
            super::super::youtube::moment_markdown_link(
                &dossier.metadata.video_id,
                seconds
            )
        );
    }
    println!("captured: {captured}");
    for hit in legacy {
        println!(
            "legacy: {} (superseded by this capture)",
            hit.path.display()
        );
    }
    println!("status: {}", options.status);
    print_parent_line(options);
    println!("id: {id}");
    println!("marker:");
    print!("{marker}");
    if !marker.ends_with('\n') {
        println!();
    }
    print_create_intake_preview(
        config,
        target_plan,
        options.keep_intake_reason.as_deref(),
    );
    println!("writes: none");
}
