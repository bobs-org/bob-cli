//! The Audible book route behind `bob ref create <Audible book>`.

use super::super::audible::AudibleLink;
use super::super::audiobook::dossier::{
    self, BookOverrides, Dossier, RenderedDossier,
};
use super::*;

const SOURCE_KIND: &str = "Audible book";
const ROUTE: &str = "audiobook";

pub(super) fn audible_book(raw: &str) -> Option<AudibleLink> {
    match AudibleLink::parse(raw)? {
        book @ AudibleLink::Book { .. } => Some(book),
        _ => None,
    }
}

pub(super) fn create_audiobook_route(
    config: &Config,
    book: AudibleLink,
    url: super::super::clip_url::WebUrl,
    scratch: &mut super::super::ScratchDir,
    options: &CreateOptions,
    recorded: &[sources_mod::RecordedSource],
) -> Result<()> {
    refuse_drm_audio(options)?;
    if let Some(selection) = options.overwrite().cloned() {
        return overwrite_audiobook(
            config, book, url, scratch, options, &selection,
        );
    }

    let tables = tables_settings()?;
    let ref_type =
        default_ref_type_for_kind("audiobook", options.ref_type.as_deref())?;
    super::check_book_birth_ref_type(&ref_type, options)?;
    let name = options
        .name
        .as_deref()
        .map(super::super::clip_url::validate_name)
        .transpose()?;
    let clock = super::super::note::capture_clock();
    let dossier = prepare_dossier(&book, options, &clock.date, scratch)?;
    // Audible aliases collapse to their canonical URL in the URL identity
    // index. Keep this as a single source key so `-f` matches the filed
    // reading's exact URL set; `audible:<market>:<ASIN>` is a query alias,
    // not a second source URL.
    let key = url.dedupe_key.clone();
    let keys = vec![key.clone()];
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
        &dossier.title,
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
            &ref_type,
        )?;
        return Ok(());
    }

    let rendered = render_dossier(&dossier, tables)?;
    let stripped = super::super::link_gate::gate_rendered_pdf(
        &rendered.pdf,
        &config.bob_dir,
    )
    .map_err(CommandError::new)?;
    let info = PdfInfo {
        title: Some(dossier.title.clone()),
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
        "{} created Highlights-ready book dossier PDF",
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
    print_facts(&dossier, false);
    println!("captured: {}", clock.stamp);
    println!("status: {}", options.status);
    print_parent_line(options);
    println!("id: {final_stem}");
    println!("capture: {}", dossier.capture_summary());
    println!(
        "pages: {installed} · size: {}",
        super::super::clip::format_bytes(bytes)
    );

    let snapshot = dossier.audible_snapshot();
    let source_pointer = super::super::web_source::persist_audiobook_store(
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

fn overwrite_audiobook(
    config: &Config,
    book: AudibleLink,
    url: super::super::clip_url::WebUrl,
    scratch: &mut super::super::ScratchDir,
    options: &CreateOptions,
    selection: &OverwriteSelection,
) -> Result<()> {
    let (early_plan, early_request, early_replacing) =
        prepare_web_overwrite(config, options, selection)?;
    if options.dry_run
        && early_plan.ref_type != "books"
        && options.book_birth.is_none()
    {
        super::super::overwrite::local::print_dry_run(
            &early_plan,
            &early_plan.title,
            early_replacing,
            options.explicit_status.as_deref(),
            options.json,
            early_request.book_selection.as_ref(),
        );
        return Ok(());
    }
    let clock = super::super::note::capture_clock();
    let dossier = prepare_dossier(&book, options, &clock.date, scratch)?;
    let snapshot = dossier.audible_snapshot();
    let audible_outline = std::str::from_utf8(&snapshot)
        .ok()
        .and_then(crate::native::books::sources::audible::from_json);
    let book_selection = super::super::create::overwrite_book_selection(
        options,
        crate::native::books::BookSourceKind::Audible,
        audible_outline.as_ref(),
        None,
    )?;
    let (plan, mut request, replacing) =
        super::super::create::prepare_local_overwrite_with_book_selection(
            config,
            options,
            selection,
            super::super::create::OverwriteSourcePolicy::Clear,
            Some(book_selection),
            Some(&dossier.title),
        )?;
    if options.dry_run {
        super::super::overwrite::local::print_dry_run(
            &plan,
            &dossier.title,
            replacing,
            options.explicit_status.as_deref(),
            options.json,
            request.book_selection.as_ref(),
        );
        return Ok(());
    }
    let tables = tables_settings()?;
    super::super::recapture::refuse_redirected_overwrite(
        config,
        &url.dedupe_key,
        &dossier.canonical_url(),
        selection,
    )?;
    let rendered = render_dossier(&dossier, tables)?;
    let stripped = super::super::link_gate::gate_rendered_pdf(
        &rendered.pdf,
        &config.bob_dir,
    )
    .map_err(CommandError::new)?;
    let title = dossier.title.clone();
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
    let (plan, source_store) = stage_web_overwrite_store_with_audible(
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

fn refuse_drm_audio(options: &CreateOptions) -> Result<()> {
    let Some(path) = &options.audio else {
        return Ok(());
    };
    let extension = path.extension().and_then(OsStr::to_str).unwrap_or("");
    if extension.eq_ignore_ascii_case("aax")
        || extension.eq_ignore_ascii_case("aaxc")
    {
        return Err(CommandError::new(
            "Audible AAX/AAXC files are DRM-locked; bob never binds them as companion audio",
        ).with_exit_code(2));
    }
    Ok(())
}

fn prepare_dossier(
    book: &AudibleLink,
    options: &CreateOptions,
    captured: &str,
    scratch: &super::super::ScratchDir,
) -> Result<Dossier> {
    let overrides = BookOverrides {
        title: options.title.clone(),
        author: options.author.clone(),
        published: options.published.clone(),
    };
    let chapters = super::audible_chapters_setting()?;
    let dossier = dossier::prepare(
        book,
        &overrides,
        captured,
        scratch.path(),
        chapters,
        Some(&fetch_progress),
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
    crate::native::style::stderr_progress_line("rendering book dossier…");
    dossier
        .render(tables)
        .map_err(|error| CommandError::new(error.render()))
}

pub(crate) fn marker_fields(
    dossier: &Dossier,
) -> Vec<(&'static str, MarkerValue)> {
    let mut fields =
        vec![("source_url", MarkerValue::String(dossier.canonical_url()))];
    if let Some(author) = &dossier.author {
        fields.push(("author", MarkerValue::String(author.clone())));
    }
    if let Some(narrator) = &dossier.narrator {
        fields.push(("narrator", MarkerValue::String(narrator.clone())));
    }
    if let Some(duration) = dossier.metadata.duration_minutes {
        fields.push((
            "duration_minutes",
            MarkerValue::Number(duration.to_string()),
        ));
    }
    if let Some(published) = &dossier.published {
        fields.push(("published", MarkerValue::String(published.clone())));
    }
    if let Some(summary) = &dossier.metadata.subtitle {
        fields.push(("summary", MarkerValue::String(summary.clone())));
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

#[allow(clippy::too_many_arguments)]
fn print_dry_run(
    config: &Config,
    styler: &Styler,
    dossier: &Dossier,
    plan: &TargetPlan,
    audio: Option<&AudioCopyPlan>,
    captured: &str,
    id: &str,
    marker: &str,
    options: &CreateOptions,
    legacy: &[sources_mod::RecordedSource],
    ref_type: &str,
) -> Result<()> {
    let snapshot = dossier.audible_snapshot();
    let candidate = (options.ref_type.as_deref().is_none()
        || options.ref_type.as_deref() == Some("books"))
    .then(|| std::str::from_utf8(&snapshot).ok())
    .flatten()
    .and_then(crate::native::books::sources::audible::from_json);
    // A books dry run previews the shared full birth plan. An external
    // target never births, so it keeps the legacy outline-only preview.
    let birth = if ref_type == "books"
        && !matches!(plan.workflow, TargetWorkflow::External)
    {
        Some(super::super::book_birth::preview_book_birth_for_create(
            config,
            &plan.stem,
            &dossier.title,
            options.book_birth.as_ref(),
            crate::native::books::BookSourceKind::Audible,
            candidate.as_ref(),
            None,
            &options.parent,
            &options.status,
            options.birth_minute,
        )?)
    } else {
        None
    };
    let outline = match &birth {
        Some(preview) => preview.selection.preview_outline().cloned(),
        None => {
            let selection = crate::native::books::select_source(
                &crate::native::books::BookBirthRequest::Automatic,
                crate::native::books::BookSourceKind::Audible,
                candidate.as_ref(),
                None,
            )
            .ok();
            selection
                .as_ref()
                .and_then(
                    crate::native::books::BookBirthSelection::preview_outline,
                )
                .cloned()
        }
    };
    let birth_json = birth.as_ref().map(super::book_birth_json);
    let relate_to =
        relate_to_preview(config, options, &plan.workflow, ref_type);
    if super::emit_json_dry_run(
        options,
        relate_to.as_ref(),
        outline.as_ref(),
        birth_json,
    ) {
        return Ok(());
    }
    println!(
        "{} would create Highlights-ready book dossier PDF",
        styler.success_prefix(true)
    );
    println!("source: {} ({SOURCE_KIND})", dossier.canonical_url());
    print_reread_or_renamed(plan, options);
    println!("pdf: {}", plan.target.display());
    match audio {
        Some(audio) => {
            println!("audio: {} (from {})", audio.dest.display(), audio.origin)
        }
        None => println!("audio: none"),
    }
    println!("sidecar_guard: {}", plan.sidecar.display());
    match &plan.workflow {
        TargetWorkflow::Intake {
            library_destination,
        } => println!("library_destination: {}", library_destination.display()),
        _ => println!("library_destination: n/a (external target)"),
    }
    print_facts(dossier, true);
    print_producer_lines(options.producer.as_ref());
    print_preview(relate_to.as_ref());
    println!("chapters: {}", chapter_line(dossier));
    println!("cover: {}", if dossier.has_cover() { "yes" } else { "no" });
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
        plan,
        options.keep_intake_reason.as_deref(),
    );
    match &birth {
        Some(preview) => super::print_human_book_birth(preview),
        None => super::print_human_chapter_outline(outline.as_ref()),
    }
    println!("writes: none");
    Ok(())
}

fn print_facts(dossier: &Dossier, origins: bool) {
    let field = |name: &str,
                 value: Option<&String>,
                 origin: Option<dossier::FieldOrigin>| {
        value.map(|value| {
            if origins {
                origin.map_or_else(
                    || format!("{name}: {value}"),
                    |origin| format!("{name}: {value} ({})", origin.label()),
                )
            } else {
                format!("{name}: {value}")
            }
        })
    };
    let title_origin = origins.then_some(dossier.title_origin);
    if let Some(line) = field("title", Some(&dossier.title), title_origin) {
        println!("{line}");
    }
    if let Some(subtitle) = &dossier.metadata.subtitle {
        let origin = origins
            .then(|| {
                dossier.metadata.source_of(
                    super::super::audiobook::metadata::AudiobookField::Subtitle,
                )
            })
            .flatten()
            .map(dossier::FieldOrigin::Audible);
        if let Some(line) = field("subtitle", Some(subtitle), origin) {
            println!("{line}");
        }
    }
    if let Some(line) = field(
        "author",
        dossier.author.as_ref(),
        origins.then_some(dossier.author_origin).flatten(),
    ) {
        println!("{line}");
    }
    if let Some(line) = field(
        "narrator",
        dossier.narrator.as_ref(),
        origins.then_some(dossier.narrator_origin).flatten(),
    ) {
        println!("{line}");
    }
    if let Some(line) = field(
        "published",
        dossier.published.as_ref(),
        origins.then_some(dossier.published_origin).flatten(),
    ) {
        println!("{line}");
    }
    if let Some(duration) = dossier.duration_display() {
        println!("duration: {duration}");
    }
}

fn chapter_line(dossier: &Dossier) -> String {
    let count = dossier.chapter_count();
    if count == 0 {
        return "none".to_string();
    }
    let muted = dossier.muted_chapter_count();
    if muted == 0 {
        format!("{count}")
    } else {
        format!("{count} ({muted} muted)")
    }
}

fn print_adapter_warnings(styler: &Styler, rendered: &RenderedDossier) {
    for warning in &rendered.warnings {
        eprintln!("{}: {warning}", styler.warning_prefix());
    }
}
