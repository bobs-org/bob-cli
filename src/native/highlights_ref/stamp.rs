//! Shared target planning, marker composition, and stamp-plus-install helpers.
//!
//! `create` writes one marker-stamped PDF into the Highlights
//! intake (`xlib/<ref_type>/<stem>.pdf`); this module owns the reusable parts:
//! resolving the target, refusing collisions, composing the marker (including
//! the optional web-provenance keys), and stamping plus atomically installing
//! a rendered PDF.
use super::*;
use lopdf::dictionary;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TargetWorkflow {
    Intake { library_destination: PathBuf },
    Library,
    External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TargetPlan {
    pub(super) target: PathBuf,
    pub(super) sidecar: PathBuf,
    pub(super) workflow: TargetWorkflow,
    pub(super) stem: String,
    pub(super) renamed_from: Option<RenamedFrom>,
    /// The target is a queued intake PDF of the same reference, and the
    /// create replaces it (`-f`). Its output says so; snapshot prints never
    /// replace one and take the next `<stem>__vN` instead.
    pub(super) replaces_queued: bool,
}

/// The base stem plus the first occupant that forced a default-target
/// rename. Rendered as
/// `renamed: <base>.pdf is taken by <occupant>; using <final>.pdf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RenamedFrom {
    pub(super) base_stem: String,
    pub(super) occupant: PathBuf,
}

/// Route-supplied identity for the default-target walk.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(super) enum DefaultTargetIdentity<'a> {
    Url {
        keys: Vec<String>,
        recorded: &'a [super::sources::RecordedSource],
    },
    Title(String),
    SourceNote {
        source_note: String,
        title: String,
    },
    AlwaysDifferent,
}

impl TargetPlan {
    pub(super) fn renamed_line(&self) -> Option<String> {
        let renamed = self.renamed_from.as_ref()?;
        Some(format!(
            "renamed: {}.pdf is taken by {}; using {}.pdf",
            renamed.base_stem,
            renamed.occupant.display(),
            self.stem,
        ))
    }

    /// `replaced queued <path>` when this create replaces a waiting intake
    /// PDF, `would replace queued <path>` in a dry run.
    pub(super) fn replaced_queued_line(&self, dry_run: bool) -> Option<String> {
        if !self.replaces_queued {
            return None;
        }
        let verb = if dry_run {
            "would replace queued"
        } else {
            "replaced queued"
        };
        Some(format!("{verb} {}", self.target.display()))
    }
}

/// Optional document Info fields set by [`stamp_and_install`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct PdfInfo {
    pub(super) title: Option<String>,
    pub(super) author: Option<String>,
}

/// Canonical insertion order for the optional provenance marker keys.
pub(super) const MARKER_EXTRA_ORDER: &[&str] = &[
    "source_url",
    FIELD_SOURCE_NOTE,
    FIELD_AGENT,
    FIELD_AGENT_URL,
    "author",
    "published",
    "duration_seconds",
    "video_format",
    "shared_at_seconds",
    "summary",
    "captured",
    "return_links",
    FIELD_HIDDEN_NOTES,
];

/// Existing names and ids that a default target must not duplicate.
/// The requested type comes first so same-reference checks retain their
/// existing preferred occupant, followed by every sibling type directory.
pub(super) struct DefaultTargetOccupancy {
    intake_dirs: Vec<PathBuf>,
    library_dirs: Vec<PathBuf>,
    reference_dirs: Vec<PathBuf>,
    reference_ids: BTreeMap<String, Vec<PathBuf>>,
}

impl DefaultTargetOccupancy {
    pub(super) fn build(config: &Config, ref_type: &str) -> Result<Self> {
        let mut reference_ids = BTreeMap::new();
        if config.ref_dir.is_dir() {
            collect_reference_ids(&config.ref_dir, &mut reference_ids)?;
        }
        Ok(Self {
            intake_dirs: type_directories(&config.xlib_dir, ref_type)?,
            library_dirs: type_directories(&config.lib_dir, ref_type)?,
            reference_dirs: type_directories(&config.ref_dir, ref_type)?,
            reference_ids,
        })
    }

    /// Every reserved path for `stem`: notes, PDFs, sidecars,
    /// `.textbundle` bundles, known companion-audio extensions,
    /// `.assets/` directories, and case-insensitive reference ids,
    /// across every type under `ref/`, `lib/`, and `xlib/`. The reread
    /// allocator walks this whole-bundle set.
    pub(super) fn occupants(&self, stem: &str) -> Vec<PathBuf> {
        self.occupants_except(stem, &[])
    }

    /// The full reservation set minus `own` (lexically normalized), so a
    /// locked filing can recheck a reread name against everything but the
    /// queued unit's own files.
    pub(super) fn occupants_except(
        &self,
        stem: &str,
        own: &[PathBuf],
    ) -> Vec<PathBuf> {
        self.collect_occupants(stem, own, true)
    }

    /// Occupants for the ordinary default-target walk: the full
    /// reservation set except companion audio. Audio keeps its targeted
    /// planner refusal (`target audio already exists … pass --force`),
    /// including the force-overwrite permission; folding it into the
    /// walk would silently rename instead of refusing.
    pub(super) fn walk_occupants(&self, stem: &str) -> Vec<PathBuf> {
        self.collect_occupants(stem, &[], false)
    }

    fn collect_occupants(
        &self,
        stem: &str,
        own: &[PathBuf],
        include_audio: bool,
    ) -> Vec<PathBuf> {
        let ignored: BTreeSet<PathBuf> =
            own.iter().map(|path| normalize_lexically(path)).collect();
        let mut occupants = Vec::new();
        let mut seen = BTreeSet::new();
        let mut add = |path: PathBuf| {
            if path.exists()
                && seen.insert(path.clone())
                && !ignored.contains(&normalize_lexically(&path))
            {
                occupants.push(path);
            }
        };

        for directory in &self.intake_dirs {
            for extension in ["pdf", "md", "textbundle"] {
                add(directory.join(stem).with_extension(extension));
            }
            if include_audio {
                for extension in super::audio::AUDIO_COMPANION_EXTENSIONS {
                    add(directory.join(stem).with_extension(extension));
                }
            }
            add(directory.join(format!("{stem}.assets")));
        }
        for directory in &self.library_dirs {
            let pdf = directory.join(stem).with_extension("pdf");
            add(pdf.clone());
            for sidecar in library_destination_sidecars(&pdf) {
                add(sidecar);
            }
            if include_audio {
                for extension in super::audio::AUDIO_COMPANION_EXTENSIONS {
                    add(directory.join(stem).with_extension(extension));
                }
            }
            add(directory.join(format!("{stem}.assets")));
        }
        for directory in &self.reference_dirs {
            add(directory.join(stem).with_extension("md"));
            add(directory.join(format!("{stem}.assets")));
        }

        if let Some(paths) = self.reference_ids.get(&stem.to_lowercase()) {
            for path in paths {
                add(path.clone());
            }
        }
        occupants
    }
}

fn type_directories(root: &Path, requested: &str) -> Result<Vec<PathBuf>> {
    let requested_path = root.join(requested);
    if !root.exists() {
        return Ok(vec![requested_path]);
    }
    if !root.is_dir() {
        return Err(CommandError::new(format!(
            "reference target root is not a directory: {}",
            root.display()
        )));
    }

    let entries = fs::read_dir(root).map_err(|error| {
        CommandError::new(format!(
            "scan reference target root {}: {error}",
            root.display()
        ))
    })?;
    let mut siblings = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            CommandError::new(format!(
                "scan reference target root {}: {error}",
                root.display()
            ))
        })?;
        let path = entry.path();
        if path.is_dir() && path != requested_path {
            siblings.push(path);
        }
    }
    siblings.sort();

    let mut directories = Vec::with_capacity(siblings.len() + 1);
    directories.push(requested_path);
    directories.extend(siblings);
    Ok(directories)
}

fn collect_reference_ids(
    directory: &Path,
    ids: &mut BTreeMap<String, Vec<PathBuf>>,
) -> Result<()> {
    let entries = fs::read_dir(directory).map_err(|error| {
        CommandError::new(format!(
            "scan reference IDs in {}: {error}",
            directory.display()
        ))
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            CommandError::new(format!(
                "scan reference IDs in {}: {error}",
                directory.display()
            ))
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| {
            CommandError::new(format!(
                "inspect reference note {}: {error}",
                path.display()
            ))
        })?;
        if file_type.is_dir() {
            let name =
                path.file_name().and_then(OsStr::to_str).unwrap_or_default();
            if !name.starts_with('.') && !name.ends_with(".assets") {
                collect_reference_ids(&path, ids)?;
            }
            continue;
        }
        let name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
        if !file_type.is_file()
            || crate::native::ref_tasks::is_conflict_copy_name(name)
            || !path
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            continue;
        }
        let contents = fs::read_to_string(&path).map_err(|error| {
            CommandError::new(format!(
                "read reference note {}: {error}",
                path.display()
            ))
        })?;
        let Some((frontmatter, _)) =
            super::frontmatter::split_frontmatter(&contents)
        else {
            continue;
        };
        let parsed =
            crate::native::ref_library::ParsedFrontmatter::parse(&frontmatter);
        let Some(id) = parsed
            .get_str("id")
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        ids.entry(id.to_lowercase()).or_default().push(path);
    }
    Ok(())
}

/// Refuse an explicit output basename already used as a reference id.
/// Exact output paths cannot be collision-suffixed without violating the
/// caller's request to keep that path.
pub(super) fn ensure_reference_id_available(
    config: &Config,
    id: &str,
) -> Result<()> {
    let mut ids = BTreeMap::new();
    if config.ref_dir.is_dir() {
        collect_reference_ids(&config.ref_dir, &mut ids)?;
    }
    if let Some(paths) = ids.get(&id.to_lowercase()) {
        let locations = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(CommandError::new(format!(
            "reference id `{id}` is already used by {locations}; choose a different --output filename"
        )));
    }
    Ok(())
}

/// Plan the default intake target `xlib/<ref_type>/<stem>.pdf`.
///
/// Walks `<stem>`, `<stem>_2`, … up to `<stem>_999`: a free candidate is
/// chosen, a candidate occupied by the same reference refuses (or is
/// overwritten with `--force` when it is the intake PDF), and a candidate
/// occupied by a different reference is skipped with the next suffix.
/// `--force` never selects a candidate owned by a different reference.
pub(super) fn plan_default_target(
    config: &Config,
    stem: &OsStr,
    ref_type: &str,
    force: bool,
    identity: &DefaultTargetIdentity<'_>,
) -> Result<TargetPlan> {
    validate_ref_type(ref_type)?;
    let base = stem
        .to_str()
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| {
            CommandError::new(
                "output filename stem is not a nonempty UTF-8 name",
            )
        })?
        .to_string();
    let occupancy = DefaultTargetOccupancy::build(config, ref_type)?;
    let mut base_first_occupant: Option<PathBuf> = None;
    for index in 1..=999 {
        let candidate = if index == 1 {
            base.clone()
        } else {
            format!("{base}_{index}")
        };
        let target = config
            .xlib_dir
            .join(ref_type)
            .join(&candidate)
            .with_extension("pdf");
        let library_destination = config
            .lib_dir
            .join(ref_type)
            .join(&candidate)
            .with_extension("pdf");
        let workflow = TargetWorkflow::Intake {
            library_destination: library_destination.clone(),
        };
        let sidecar = target.with_extension("md");
        let ref_note = config
            .ref_dir
            .join(ref_type)
            .join(&candidate)
            .with_extension("md");
        let occupants = occupancy.walk_occupants(&candidate);
        if index == 1
            && let Some(first) = occupants.first().cloned()
        {
            base_first_occupant = Some(first);
        }
        if occupants.is_empty() {
            let plan = TargetPlan {
                target: target.clone(),
                sidecar: sidecar.clone(),
                workflow: workflow.clone(),
                stem: candidate.clone(),
                renamed_from: None,
                replaces_queued: false,
            };
            // Free candidates pass trivially; keep the strict checks as
            // the single source of truth.
            refuse_target_collisions(&target, &sidecar, &workflow, force)?;
            if candidate == base {
                return Ok(plan);
            }
            return Ok(TargetPlan {
                renamed_from: base_first_occupant.map(|occupant| RenamedFrom {
                    base_stem: base.clone(),
                    occupant,
                }),
                ..plan
            });
        }
        let same = candidate_is_same_reference(
            &target,
            &library_destination,
            &ref_note,
            identity,
        );
        if !same {
            continue;
        }
        // Same reference: library or ref-note occupants always refuse;
        // an intake-only occupant refuses without --force and overwrites
        // with --force (keeping the library/sidecar checks).
        let has_library_or_note = occupants.iter().any(|occupant| {
            occupant == &library_destination
                || occupant == &ref_note
                || library_destination_sidecars(&library_destination)
                    .contains(occupant)
        });
        if has_library_or_note {
            let primary = occupants
                .iter()
                .find(|occupant| {
                    *occupant == &library_destination
                        || *occupant == &ref_note
                        || library_destination_sidecars(&library_destination)
                            .contains(occupant)
                })
                .cloned()
                .unwrap_or_else(|| library_destination.clone());
            let copy = super::duplicate::copy_from_occupant(config, &primary);
            let title = match identity {
                DefaultTargetIdentity::Title(title) => title.clone(),
                DefaultTargetIdentity::SourceNote { title, .. } => {
                    title.clone()
                }
                DefaultTargetIdentity::Url { keys, .. } => {
                    keys.first().cloned().unwrap_or_else(|| copy.stem.clone())
                }
                DefaultTargetIdentity::AlwaysDifferent => copy.stem.clone(),
            };
            let refusal = super::duplicate::AlreadyCaptured::new(
                title,
                vec![copy],
                vec![
                    super::duplicate::Remedy::new(
                        "-N <name>",
                        "capture under a different name",
                    ),
                    super::duplicate::Remedy::new(
                        "-L",
                        format!(
                            "add audio with bob ref create {} --listen",
                            library_destination.display()
                        ),
                    ),
                ],
            );
            let styler = crate::native::style::Styler::detect();
            return Err(CommandError::new(refusal.render(&styler)));
        }
        if !force {
            let copy = super::duplicate::copy_from_occupant(config, &target);
            let title = match identity {
                DefaultTargetIdentity::Title(title) => title.clone(),
                DefaultTargetIdentity::SourceNote { title, .. } => {
                    title.clone()
                }
                DefaultTargetIdentity::Url { keys, .. } => {
                    keys.first().cloned().unwrap_or_else(|| copy.stem.clone())
                }
                DefaultTargetIdentity::AlwaysDifferent => copy.stem.clone(),
            };
            let refusal = super::duplicate::AlreadyCaptured::new(
                title,
                vec![copy],
                vec![
                    super::duplicate::Remedy::new(
                        "-f",
                        "replace the queued PDF",
                    ),
                    super::duplicate::Remedy::new(
                        "-L",
                        format!(
                            "add audio with bob ref create {} --listen",
                            library_destination.display()
                        ),
                    ),
                ],
            );
            let styler = crate::native::style::Styler::detect();
            return Err(CommandError::new(refusal.render(&styler)));
        }
        // --force same-intake overwrite: the library/sidecar checks stay.
        refuse_target_collisions(&target, &sidecar, &workflow, force)?;
        let replaces_queued = target.exists();
        if candidate == base {
            return Ok(TargetPlan {
                target,
                sidecar,
                workflow,
                stem: candidate,
                renamed_from: None,
                replaces_queued,
            });
        }
        return Ok(TargetPlan {
            target,
            sidecar,
            workflow,
            stem: candidate,
            renamed_from: base_first_occupant.map(|occupant| RenamedFrom {
                base_stem: base.clone(),
                occupant,
            }),
            replaces_queued,
        });
    }
    Err(CommandError::new(format!(
        "no free default filename for {base}; pass -N/--name or -o/--output"
    )))
}

#[allow(dead_code)]
fn normalize_title_for_report(identity: &DefaultTargetIdentity<'_>) -> String {
    match identity {
        DefaultTargetIdentity::Title(title) => {
            format!("title {}", title.trim())
        }
        DefaultTargetIdentity::SourceNote { title, .. } => {
            format!("title {}", title.trim())
        }
        DefaultTargetIdentity::Url { keys, .. } => {
            keys.first().cloned().unwrap_or_else(|| "url".to_string())
        }
        DefaultTargetIdentity::AlwaysDifferent => "stem".to_string(),
    }
}

/// Per-candidate identity: only intake/library PDFs (local title routes)
/// and, for URL routes, recorded ref notes count. Sidecar-only,
/// ref-note-only (local), and unmarked-PDF occupants are always a
/// different reference.
fn candidate_is_same_reference(
    intake_pdf: &Path,
    library_pdf: &Path,
    ref_note: &Path,
    identity: &DefaultTargetIdentity<'_>,
) -> bool {
    match identity {
        DefaultTargetIdentity::AlwaysDifferent => false,
        DefaultTargetIdentity::Title(planned) => {
            title_matches_pdf(planned, intake_pdf)
                || title_matches_pdf(planned, library_pdf)
        }
        DefaultTargetIdentity::SourceNote { source_note, .. } => {
            source_note_matches_note(source_note, ref_note)
                || source_note_matches_pdf(source_note, intake_pdf)
                || source_note_matches_pdf(source_note, library_pdf)
        }
        DefaultTargetIdentity::Url { keys, recorded } => {
            recorded.iter().any(|hit| {
                keys.contains(&hit.dedupe_key)
                    && (normalize_lexically(&hit.path)
                        == normalize_lexically(intake_pdf)
                        || (hit.is_ref_note
                            && hit.source_pdf.is_some()
                            && normalize_lexically(&hit.path)
                                == normalize_lexically(ref_note)))
            })
        }
    }
}

fn source_note_matches_note(planned: &str, path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(contents) = std::fs::read_to_string(path) else {
        return false;
    };
    let Some((frontmatter, _)) =
        super::frontmatter::split_frontmatter(&contents)
    else {
        return false;
    };
    let parsed =
        crate::native::ref_library::ParsedFrontmatter::parse(&frontmatter);
    parsed.get_str("source_note").is_some_and(|candidate| {
        super::birth::normalize_source_note(candidate)
            == super::birth::normalize_source_note(planned)
    })
}

fn source_note_matches_pdf(planned: &str, path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(marker) = super::marker::read_pdf_marker(path) else {
        return false;
    };
    let Ok(projection) = super::marker::parse_marker(&marker.contents) else {
        return false;
    };
    projection
        .get("source_note")
        .and_then(MarkerValue::as_string)
        .is_some_and(|candidate| {
            super::birth::normalize_source_note(candidate)
                == super::birth::normalize_source_note(planned)
        })
}

/// Trim, collapse whitespace, and lowercase for title comparisons.
pub(super) fn normalize_title(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// True when the PDF at `path` carries the planned title as its page-1
/// marker `title` or its raw Info `Title`.
pub(super) fn title_matches_pdf(planned: &str, path: &Path) -> bool {
    let wanted = normalize_title(planned);
    if wanted.is_empty() || !path.is_file() {
        return false;
    }
    if let Ok(marker) = super::marker::read_pdf_marker(path)
        && let Ok(projection) = super::marker::parse_marker(&marker.contents)
        && let Some(title) =
            projection.get("title").and_then(|value| value.as_string())
        && normalize_title(title) == wanted
    {
        return true;
    }
    if let Some(info) = super::pdf_meta::raw_info_title(path)
        && normalize_title(&info) == wanted
    {
        return true;
    }
    false
}

/// Plan an exact `--output` target path.
pub(super) fn plan_exact_output(
    config: &Config,
    output: &Path,
    force: bool,
) -> Result<TargetPlan> {
    let target = resolve_exact_output_path(output)?;
    validate_pdf_output_path(&target)?;
    let workflow = classify_target(config, &target)?;
    let sidecar = target.with_extension("md");
    refuse_target_collisions(&target, &sidecar, &workflow, force)?;
    let stem = target
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_string();
    Ok(TargetPlan {
        target,
        sidecar,
        workflow,
        stem,
        renamed_from: None,
        replaces_queued: false,
    })
}

pub(super) fn refuse_target_collisions(
    target: &Path,
    sidecar: &Path,
    workflow: &TargetWorkflow,
    force: bool,
) -> Result<()> {
    if sidecar.exists() {
        return Err(CommandError::new(format!(
            "refusing to create {} because Highlights would treat the existing Markdown file as its sidecar: {}",
            target.display(),
            sidecar.display()
        )));
    }
    if let TargetWorkflow::Intake {
        library_destination,
    } = workflow
    {
        if library_destination.exists() {
            return Err(CommandError::new(format!(
                "refusing to create {} because the library destination already exists: {}; remove or rename the archived copy before recreating it (bob ref scan would refuse to move the new PDF over it)\nhint: to add audio to that capture, run bob ref create {} --listen",
                target.display(),
                library_destination.display(),
                library_destination.display()
            )));
        }
        for library_sidecar in library_destination_sidecars(library_destination)
        {
            if library_sidecar.exists() {
                return Err(CommandError::new(format!(
                    "refusing to create {} because the library destination sidecar already exists: {}; remove or rename the archived sidecar before recreating it (bob ref scan would refuse to move the new PDF sidecar over it)",
                    target.display(),
                    library_sidecar.display()
                )));
            }
        }
    }
    if target.exists() && !force {
        let hint = match workflow {
            TargetWorkflow::Intake {
                library_destination,
            } => format!(
                "to add audio to that capture, run bob ref create {} --listen",
                library_destination.display()
            ),
            _ => format!(
                "to add audio to that capture, run bob ref create {} --listen",
                target.display()
            ),
        };
        return Err(CommandError::new(format!(
            "target PDF already exists: {}; pass --force to overwrite it\nhint: {hint}",
            target.display()
        )));
    }
    Ok(())
}

pub(super) fn resolve_exact_output_path(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(CommandError::new(
            "output path must include a nonempty filename with a .pdf extension",
        ));
    }
    let cwd = env::current_dir().map_err(|error| {
        CommandError::new(format!("resolve current directory: {error}"))
    })?;
    Ok(resolve_exact_output_path_from(path, &cwd))
}

/// Check presence at the same expanded, absolute path used by the exact
/// output planner. Callers use this only to preserve the old overwrite
/// permission; the planner remains responsible for validating the path.
pub(super) fn exact_output_exists(path: &Path) -> Result<bool> {
    Ok(resolve_exact_output_path(path)?.exists())
}

pub(super) fn resolve_exact_output_path_from(
    path: &Path,
    cwd: &Path,
) -> PathBuf {
    let expanded = bob_env::expand_tilde(path);
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    normalize_lexically(&absolute)
}

pub(super) fn validate_pdf_output_path(path: &Path) -> Result<()> {
    let file_name = path
        .file_name()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            CommandError::new(format!(
                "output path must include a nonempty filename: {}",
                path.display()
            ))
        })?;
    let is_pdf = Path::new(file_name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"));
    if !is_pdf {
        return Err(CommandError::new(format!(
            "output path must have a .pdf extension: {}",
            path.display()
        )));
    }
    Ok(())
}

pub(super) fn classify_target(
    config: &Config,
    target: &Path,
) -> Result<TargetWorkflow> {
    let intake = resolve_exact_output_path(&config.xlib_dir)?;
    let library = resolve_exact_output_path(&config.lib_dir)?;
    if let Some(relative) = relative_inside(target, &intake) {
        return Ok(TargetWorkflow::Intake {
            library_destination: library.join(relative),
        });
    }
    if path_is_inside(target, &library) {
        return Ok(TargetWorkflow::Library);
    }
    Ok(TargetWorkflow::External)
}

pub(super) fn relative_inside(child: &Path, parent: &Path) -> Option<PathBuf> {
    let child = normalize_lexically(child);
    let parent = normalize_lexically(parent);
    child.strip_prefix(parent).ok().and_then(|relative| {
        (!relative.as_os_str().is_empty()).then(|| relative.to_path_buf())
    })
}

pub(super) fn path_is_inside(child: &Path, parent: &Path) -> bool {
    relative_inside(child, parent).is_some()
}

/// Containment against canonicalized directories: resolves symlinks and
/// relative vault paths (`-b vault`) so a relative or symlinked vault
/// still matches. Falls back to lexical comparison when canonicalization
/// fails.
pub(super) fn relative_inside_canonical(
    child: &Path,
    parent: &Path,
) -> Option<PathBuf> {
    if let (Ok(child_c), Ok(parent_c)) =
        (std::fs::canonicalize(child), std::fs::canonicalize(parent))
        && let Some(rel) = relative_inside(&child_c, &parent_c)
    {
        return Some(rel);
    }
    relative_inside(child, parent)
}

pub(super) fn path_is_inside_canonical(child: &Path, parent: &Path) -> bool {
    relative_inside_canonical(child, parent).is_some()
}

pub(super) fn normalize_lexically(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match components.last() {
                Some(Component::Normal(_)) => {
                    components.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                _ => components.push(component),
            },
            other => components.push(other),
        }
    }
    components.iter().collect()
}

pub(super) fn library_destination_sidecars(
    library_destination: &Path,
) -> [PathBuf; 2] {
    [
        library_destination.with_extension("md"),
        library_destination.with_extension("textbundle"),
    ]
}

pub(super) fn validate_ref_type(ref_type: &str) -> Result<()> {
    let path = Path::new(ref_type);
    let mut components = path.components();
    let valid = matches!(
        components.next(),
        Some(Component::Normal(value)) if !value.is_empty()
    ) && components.next().is_none();
    if !valid {
        return Err(CommandError::new(format!(
            "ref type must be one directory name, not a path: {ref_type:?}"
        )));
    }
    Ok(())
}

/// Append both producer scalar extras as a unit. Name-only credits omit
/// `agent_url`; an absent producer adds nothing.
pub(super) fn push_producer_extras(
    extras: &mut Vec<(&str, MarkerValue)>,
    producer: Option<&crate::native::agent_producer::AgentProducer>,
) {
    let Some(producer) = producer else {
        return;
    };
    extras.push((FIELD_AGENT, MarkerValue::String(producer.name.clone())));
    if let Some(url) = &producer.url {
        extras.push((FIELD_AGENT_URL, MarkerValue::String(url.clone())));
    }
}

/// Compose a page-1 marker with the required keys plus the optional
/// provenance extras (`source_url`, `author`, `published`, `captured`,
/// `return_links`, `hidden_notes`). Extras are inserted in
/// [`MARKER_EXTRA_ORDER`] order; empty strings are skipped. Values keep
/// their [`MarkerValue`] shape so `return_links` rides as a boolean and
/// `hidden_notes` as a number.
pub(super) fn compose_marker(
    status: &str,
    parent: &str,
    title: &str,
    id: Option<&str>,
    extras: &[(&str, MarkerValue)],
) -> Result<String> {
    validate_marker_parent_value(
        parent,
        2,
        &MarkerValue::String(parent.to_string()),
    )?;
    let mut projection = Projection::new();
    projection.insert(
        FIELD_STATUS.to_string(),
        MarkerValue::String(status.to_string()),
    );
    projection.insert(
        FIELD_PARENT.to_string(),
        MarkerValue::String(format!("[[{parent}]]")),
    );
    projection
        .insert("title".to_string(), MarkerValue::String(title.to_string()));
    if let Some(id) = id {
        projection
            .insert(FIELD_ID.to_string(), MarkerValue::String(id.to_string()));
    }
    let mut ordered: Vec<(&str, &MarkerValue)> = extras
        .iter()
        .map(|(key, value)| (*key, value))
        .filter(|(_, value)| {
            !matches!(value, MarkerValue::String(text) if text.is_empty())
        })
        .collect();
    ordered.sort_by_key(|(key, _)| {
        MARKER_EXTRA_ORDER
            .iter()
            .position(|ordered| ordered == key)
            .unwrap_or(MARKER_EXTRA_ORDER.len())
    });
    for (key, value) in ordered {
        projection.insert(key.to_string(), value.clone());
    }
    canonicalize_source_note(&mut projection, "create marker")?;
    validate_required_marker_keys(&projection, "create marker")?;
    let marker = render_marker(&projection)?;
    let normalized = parse_marker_with_normalization(&marker)?;
    validate_required_marker_keys(&normalized.projection, "create marker")?;
    render_marker(&normalized.projection)
}

pub(super) fn embed_marker(
    document: &mut Document,
    marker: &str,
) -> Result<()> {
    let first_page_id = document
        .page_iter()
        .next()
        .ok_or_else(|| CommandError::new("rendered PDF has no first page"))?;
    let annotation_id = document.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Text",
        "Rect" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(24),
            Object::Integer(24),
        ],
        "Contents" => pdf_text_string(marker),
    });
    let annotation = Object::Reference(annotation_id);
    let annots = document
        .get_dictionary(first_page_id)
        .ok()
        .and_then(|page| page.get(b"Annots").ok())
        .cloned();

    match annots {
        None => document
            .get_object_mut(first_page_id)
            .and_then(Object::as_dict_mut)
            .map_err(|error| {
                CommandError::new(format!(
                    "read rendered PDF first page: {error}"
                ))
            })?
            .set("Annots", Object::Array(vec![annotation])),
        Some(Object::Array(_)) => {
            let array = document
                .get_object_mut(first_page_id)
                .and_then(Object::as_dict_mut)
                .and_then(|page| page.get_mut(b"Annots"))
                .and_then(Object::as_array_mut)
                .map_err(|error| {
                    CommandError::new(format!(
                        "read rendered PDF page annotations: {error}"
                    ))
                })?;
            array.insert(0, annotation);
        }
        Some(Object::Reference(id)) => {
            let array = document
                .get_object_mut(id)
                .and_then(Object::as_array_mut)
                .map_err(|error| {
                    CommandError::new(format!(
                        "read rendered PDF annotation array: {error}"
                    ))
                })?;
            array.insert(0, annotation);
        }
        Some(_) => {
            return Err(CommandError::new(
                "rendered PDF first-page /Annots value is not an array",
            ));
        }
    }
    Ok(())
}

/// Load a rendered PDF, count its pages, embed the marker, stamp the
/// optional document Info fields, and install it at `target` through the
/// guarded publication boundary. Returns the page count.
pub(super) fn stamp_and_install(
    rendered_pdf: &Path,
    target: &Path,
    marker: &str,
    info: &PdfInfo,
) -> Result<usize> {
    let session = MarkerWriteSession::for_explicit_write()?;
    stamp_and_install_with(&session, rendered_pdf, target, marker, info, None)
}

/// [`stamp_and_install`] with an injected coordination session and an
/// optional companion-audio plan. Stamping stays private; the audio copy
/// and the public save run only after the grant and destination recheck,
/// so a hold installs neither. A save failure removes audio this call
/// installed.
pub(super) fn stamp_and_install_with(
    session: &MarkerWriteSession,
    rendered_pdf: &Path,
    target: &Path,
    marker: &str,
    info: &PdfInfo,
    audio: Option<&AudioCopyPlan>,
) -> Result<usize> {
    stamp_and_install_with_carry(
        session,
        rendered_pdf,
        target,
        marker,
        info,
        audio,
        None,
        None,
    )
}

pub(super) fn stamp_and_install_with_carry(
    session: &MarkerWriteSession,
    rendered_pdf: &Path,
    target: &Path,
    marker: &str,
    info: &PdfInfo,
    audio: Option<&AudioCopyPlan>,
    carry: Option<&super::local_links::carry::CarryPlan>,
    vault_root: Option<&Path>,
) -> Result<usize> {
    let mut document = Document::load(rendered_pdf).map_err(|error| {
        CommandError::new(format!(
            "read rendered PDF {}: {error}",
            rendered_pdf.display()
        ))
    })?;
    let page_count = document.get_pages().len();
    embed_marker(&mut document, marker)?;
    if info.title.is_some() || info.author.is_some() {
        set_pdf_info(&mut document, info)?;
    }
    let snapshot = super::publish::capture_destination(target)?;
    super::publish::publish_public_pdf(session, target, &snapshot, || {
        let created_carry = match (carry, vault_root) {
            (Some(plan), Some(vault)) => Some(plan.install(vault)?),
            _ => None,
        };
        let created = match super::companion::copy_audio_for_install(audio) {
            Ok(created) => created,
            Err(error) => {
                if let (Some(plan), Some(vault), Some(created)) =
                    (carry, vault_root, created_carry.as_deref())
                {
                    plan.rollback(vault, created);
                }
                return Err(error);
            }
        };
        let installed = if snapshot.is_absent() {
            super::publish::save_pdf_no_clobber(target, &mut document)
        } else {
            atomic_save_pdf(target, &mut document)
        };
        if let Err(error) = installed {
            super::companion::cleanup_audio_on_failure(created.as_ref());
            if let (Some(plan), Some(vault), Some(created)) =
                (carry, vault_root, created_carry.as_deref())
            {
                plan.rollback(vault, created);
            }
            return Err(error);
        }
        Ok(page_count)
    })
}

/// [`stamp_and_install_with`] for a `--listen` episode: the narration
/// output is installed inside the granted boundary with the same
/// listen-audio checks the pre-grant sequence ran, so a hold installs
/// neither the episode nor the PDF. A save failure removes the episode
/// this call installed.
pub(super) fn stamp_and_install_with_listen(
    session: &MarkerWriteSession,
    rendered_pdf: &Path,
    target: &Path,
    marker: &str,
    info: &PdfInfo,
    flow: &ListenFlow,
    force: bool,
    carry: Option<(&super::local_links::carry::CarryPlan, &Path)>,
) -> Result<usize> {
    let mut document = Document::load(rendered_pdf).map_err(|error| {
        CommandError::new(format!(
            "read rendered PDF {}: {error}",
            rendered_pdf.display()
        ))
    })?;
    let page_count = document.get_pages().len();
    embed_marker(&mut document, marker)?;
    if info.title.is_some() || info.author.is_some() {
        set_pdf_info(&mut document, info)?;
    }
    let snapshot = super::publish::capture_destination(target)?;
    super::publish::publish_public_pdf(session, target, &snapshot, || {
        let created_carry = match carry {
            Some((plan, vault)) => Some(plan.install(vault)?),
            None => None,
        };
        let created = match super::listen::install_listen_audio(flow, force) {
            Ok(created) => created,
            Err(error) => {
                if let (Some((plan, vault)), Some(created)) =
                    (carry, created_carry.as_deref())
                {
                    plan.rollback(vault, created);
                }
                return Err(error);
            }
        };
        let installed = if snapshot.is_absent() {
            super::publish::save_pdf_no_clobber(target, &mut document)
        } else {
            atomic_save_pdf(target, &mut document)
        };
        if let Err(error) = installed {
            super::companion::cleanup_audio_on_failure(created.as_ref());
            if let (Some((plan, vault)), Some(created)) =
                (carry, created_carry.as_deref())
            {
                plan.rollback(vault, created);
            }
            return Err(error);
        }
        Ok(page_count)
    })
}

pub(super) fn set_pdf_info_for_route(
    document: &mut Document,
    info: &PdfInfo,
) -> Result<()> {
    set_pdf_info(document, info)
}

fn set_pdf_info(document: &mut Document, info: &PdfInfo) -> Result<()> {
    let info_id = match document.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => *id,
        Ok(Object::Dictionary(_)) => {
            let id = document.add_object(dictionary! {});
            copy_inline_info(document, id)?;
            id
        }
        _ => {
            let id = document.add_object(dictionary! {});
            document.trailer.set("Info", Object::Reference(id));
            id
        }
    };
    let fields: [(&str, Option<&String>); 2] = [
        ("Title", info.title.as_ref()),
        ("Author", info.author.as_ref()),
    ];
    let info_dict = document
        .get_object_mut(info_id)
        .and_then(Object::as_dict_mut)
        .map_err(|error| {
            CommandError::new(format!("read PDF document Info: {error}"))
        })?;
    for (key, value) in fields {
        if let Some(value) = value {
            info_dict.set(key, pdf_text_string(value));
        }
    }
    Ok(())
}

/// Move an inline (non-indirect) trailer Info dictionary into a fresh
/// indirect object so [`set_pdf_info`] has one place to write fields.
fn copy_inline_info(document: &mut Document, info_id: ObjectId) -> Result<()> {
    let inline = match document.trailer.get(b"Info") {
        Ok(Object::Dictionary(inline)) => inline.clone(),
        _ => {
            return Err(CommandError::new(
                "read PDF document Info: expected a dictionary",
            ));
        }
    };
    document
        .get_object_mut(info_id)
        .and_then(Object::as_dict_mut)
        .map_err(|error| {
            CommandError::new(format!("read PDF document Info: {error}"))
        })?
        .extend(&inline);
    document.trailer.set("Info", Object::Reference(info_id));
    Ok(())
}

pub(super) fn print_next_step(plan: &TargetPlan) {
    match &plan.workflow {
        TargetWorkflow::Intake { .. } | TargetWorkflow::Library => {
            println!("next: bob ref scan");
        }
        TargetWorkflow::External => {
            println!(
                "scan: recursive scan will not discover this PDF because it is outside the configured library and intake directories"
            );
            println!("next: bob ref sync {}", plan.target.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::Stream;

    struct TempDir {
        _dir: tempfile::TempDir,
        path: PathBuf,
    }

    impl TempDir {
        fn new(_name: &str) -> Self {
            let dir = tempfile::tempdir().expect("create temp directory");
            let path = dir.path().to_path_buf();
            Self { _dir: dir, path }
        }
    }

    fn config(root: &Path) -> Config {
        Config {
            bob_dir: root.to_path_buf(),
            lib_dir: root.join("lib"),
            ref_dir: root.join("ref"),
            xlib_dir: root.join("xlib"),
        }
    }

    fn intake_destination(plan: &TargetPlan) -> &Path {
        match &plan.workflow {
            TargetWorkflow::Intake {
                library_destination,
            } => library_destination,
            other => panic!("expected intake workflow, got {other:?}"),
        }
    }

    /// Minimal one-page PDF fixture. When `with_annots` is set, page 1
    /// already carries an `/Annots` array holding one standalone note.
    fn write_minimal_pdf(path: &Path, with_annots: bool) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture parent");
        }
        let mut document = Document::with_version("1.4");
        let pages_id = document.new_object_id();
        let content_id =
            document.add_object(Stream::new(dictionary! {}, Vec::new()));
        let mut page = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(612),
                Object::Integer(792),
            ],
            "Contents" => content_id,
        };
        if with_annots {
            let existing = document.add_object(dictionary! {
                "Type" => "Annot",
                "Subtype" => "Text",
                "Rect" => vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(24),
                    Object::Integer(24),
                ],
                "Contents" => pdf_text_string("existing note"),
            });
            page.set(
                "Annots",
                Object::Array(vec![Object::Reference(existing)]),
            );
        }
        let page_id = document.add_object(page);
        document.set_object(
            pages_id,
            dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            },
        );
        let catalog_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        document.trailer.set("Root", catalog_id);
        document.save(path).expect("save fixture PDF");
    }

    /// One-page PDF whose `/Annots` hold URI link actions.
    fn write_pdf_with_uri_links(path: &Path, uris: &[&str]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture parent");
        }
        let mut document = Document::with_version("1.4");
        let pages_id = document.new_object_id();
        let content_id =
            document.add_object(Stream::new(dictionary! {}, Vec::new()));
        let mut annots = Vec::new();
        for (index, uri) in uris.iter().enumerate() {
            let y = 700 - (index as i64 * 20);
            let action = document.add_object(dictionary! {
                "S" => "URI",
                "URI" => Object::string_literal(*uri),
            });
            annots.push(Object::Reference(document.add_object(dictionary! {
                "Type" => "Annot",
                "Subtype" => "Link",
                "Rect" => vec![
                    Object::Integer(10),
                    Object::Integer(y),
                    Object::Integer(100),
                    Object::Integer(y + 16),
                ],
                "A" => Object::Reference(action),
            })));
        }
        let page = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(612),
                Object::Integer(792),
            ],
            "Contents" => content_id,
            "Annots" => Object::Array(annots),
        };
        let page_id = document.add_object(page);
        document.set_object(
            pages_id,
            dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            },
        );
        let catalog_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        document.trailer.set("Root", catalog_id);
        document.save(path).expect("save URI fixture PDF");
    }

    fn annotation_uris(path: &Path) -> Vec<String> {
        let document = Document::load(path).expect("load stamped PDF");
        let mut uris = Vec::new();
        for object in document.objects.values() {
            let Object::Dictionary(dict) = object else {
                continue;
            };
            if !matches!(dict.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Link")
            {
                continue;
            }
            let Ok(action_obj) = dict.get(b"A") else {
                continue;
            };
            let action = match action_obj {
                Object::Reference(id) => document.get_dictionary(*id).ok(),
                Object::Dictionary(d) => Some(d),
                _ => None,
            };
            let Some(action) = action else {
                continue;
            };
            let Ok(uri_obj) = action.get(b"URI") else {
                continue;
            };
            let uri = match uri_obj {
                Object::String(bytes, _) => {
                    String::from_utf8_lossy(bytes).into_owned()
                }
                Object::Reference(id) => match document.get_object(*id) {
                    Ok(Object::String(bytes, _)) => {
                        String::from_utf8_lossy(bytes).into_owned()
                    }
                    _ => continue,
                },
                _ => continue,
            };
            uris.push(uri);
        }
        uris
    }

    fn annotation_count(path: &Path) -> usize {
        let document = Document::load(path).expect("load stamped PDF");
        let first_page_id = document.page_iter().next().expect("first page");
        annotation_ids_for_page(&document, first_page_id)
            .expect("annotation ids")
            .len()
    }

    fn info_string(path: &Path, key: &[u8]) -> Option<String> {
        let document = Document::load(path).expect("load stamped PDF");
        let info = document.trailer.get(b"Info").ok()?;
        let dictionary = match info {
            Object::Reference(id) => document.get_dictionary(*id).ok()?,
            Object::Dictionary(dictionary) => dictionary,
            _ => return None,
        };
        dictionary
            .get(key)
            .ok()
            .and_then(|value| decode_text_string(value).ok())
    }

    fn always_different() -> DefaultTargetIdentity<'static> {
        DefaultTargetIdentity::AlwaysDifferent
    }

    fn title_identity(title: &str) -> DefaultTargetIdentity<'static> {
        DefaultTargetIdentity::Title(title.to_string())
    }

    fn write_stamped_pdf(target: &Path, title: &str) {
        let rendered = target.with_extension("render.pdf");
        write_minimal_pdf(&rendered, false);
        let marker = compose_marker("ready", "obsidian_ref", title, None, &[])
            .expect("marker");
        stamp_and_install(
            &rendered,
            target,
            &marker,
            &PdfInfo {
                title: Some(title.to_string()),
                author: None,
            },
        )
        .expect("stamp occupant");
        let _ = fs::remove_file(&rendered);
    }

    fn write_info_only_pdf(target: &Path, info_title: &str) {
        write_minimal_pdf(target, false);
        let mut document = Document::load(target).expect("load info-only PDF");
        set_pdf_info(
            &mut document,
            &PdfInfo {
                title: Some(info_title.to_string()),
                author: None,
            },
        )
        .expect("set info title");
        document.save(target).expect("save info-only PDF");
    }

    #[test]
    fn default_target_derives_ref_type_output_and_valid_marker() {
        let temp = TempDir::new("plan");
        let plan = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "books",
            false,
            &always_different(),
        )
        .expect("plan");

        assert_eq!(plan.target, temp.path.join("xlib/books/report.pdf"));
        assert_eq!(plan.sidecar, temp.path.join("xlib/books/report.md"));
        assert_eq!(plan.stem, "report");
        assert_eq!(plan.renamed_from, None);
        assert_eq!(
            intake_destination(&plan),
            temp.path.join("lib/books/report.pdf")
        );
        let marker =
            compose_marker("ready", "obsidian_ref", "Report", None, &[])
                .expect("marker");
        let parsed = parse_marker_with_normalization(&marker).expect("marker");
        assert_eq!(
            parsed.projection.get(FIELD_PARENT),
            Some(&MarkerValue::String("[[obsidian_ref]]".to_string()))
        );
        assert_eq!(
            parsed.projection.get(FIELD_STATUS),
            Some(&MarkerValue::String("ready".to_string()))
        );
        assert!(!parsed.projection.contains_key(FIELD_ID));
    }

    #[test]
    fn default_target_rejects_bad_stem_and_ref_type() {
        let temp = TempDir::new("plan-invalid");
        let config = config(&temp.path);
        assert!(plan_default_target(
            &config,
            OsStr::new(""),
            "chat",
            false,
            &always_different(),
        )
        .is_err());
        assert!(plan_default_target(
            &config,
            OsStr::new("report"),
            "papers/deep",
            false,
            &always_different(),
        )
        .is_err());
    }

    #[test]
    fn default_target_free_base_has_no_rename() {
        let temp = TempDir::new("free");
        let plan = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("Report"),
        )
        .expect("free base");
        assert_eq!(plan.stem, "report");
        assert_eq!(plan.renamed_from, None);
    }

    #[test]
    fn default_target_suffixes_each_occupant_kind() {
        // Every occupant kind counts as occupied; with a different
        // reference each bumps to `_2` with a `renamed:` record.
        let cases: &[(&str, &str)] = &[
            ("intake-pdf", "xlib/chat/report.pdf"),
            ("intake-md", "xlib/chat/report.md"),
            ("intake-bundle", "xlib/chat/report.textbundle"),
            ("library-pdf", "lib/chat/report.pdf"),
            ("library-md", "lib/chat/report.md"),
            ("library-bundle", "lib/chat/report.textbundle"),
            ("ref-note", "ref/chat/report.md"),
        ];
        for (name, relative) in cases {
            let temp = TempDir::new(&format!("suffix-{name}"));
            let occupant = temp.path.join(relative);
            if relative.ends_with(".textbundle") {
                fs::create_dir_all(&occupant).expect("create bundle dir");
            } else {
                fs::create_dir_all(occupant.parent().expect("occupant parent"))
                    .expect("create occupant parent");
                fs::write(&occupant, b"existing").expect("write occupant");
            }
            let plan = plan_default_target(
                &config(&temp.path),
                OsStr::new("report"),
                "chat",
                false,
                &title_identity("A Different Title"),
            )
            .unwrap_or_else(|error| {
                panic!("{name} must suffix, got error: {error}")
            });
            assert_eq!(plan.stem, "report_2", "{name}");
            assert_eq!(
                plan.target,
                temp.path.join("xlib/chat/report_2.pdf"),
                "{name}"
            );
            let renamed = plan.renamed_from.as_ref().expect("renamed");
            assert_eq!(renamed.base_stem, "report", "{name}");
            assert_eq!(renamed.occupant, occupant, "{name}");
            let line = plan.renamed_line().expect("renamed line");
            assert!(
                line == format!(
                    "renamed: report.pdf is taken by {}; using report_2.pdf",
                    occupant.display()
                ),
                "{name}: {line}"
            );
        }
    }

    #[test]
    fn default_target_collision_walk_covers_other_ref_type_directories() {
        let cases = [("xlib", "pdf"), ("lib", "pdf"), ("ref", "md")];
        for (root, extension) in cases {
            let temp = TempDir::new(&format!("cross-type-{root}"));
            let occupant = temp
                .path
                .join(root)
                .join("papers")
                .join(format!("report.{extension}"));
            fs::create_dir_all(occupant.parent().expect("occupant parent"))
                .expect("create occupant parent");
            fs::write(&occupant, b"existing").expect("write occupant");

            let plan = plan_default_target(
                &config(&temp.path),
                OsStr::new("report"),
                "chat",
                false,
                &title_identity("Different"),
            )
            .expect("cross-type occupant should suffix");

            assert_eq!(plan.stem, "report_2", "{root}");
            assert_eq!(
                plan.renamed_from.expect("renamed").occupant,
                occupant,
                "{root}"
            );
        }
    }

    #[test]
    fn default_target_collision_walk_reserves_ids_from_other_ref_types() {
        let temp = TempDir::new("cross-type-id");
        let reference = temp.path.join("ref/papers/old-name.md");
        fs::create_dir_all(reference.parent().expect("reference parent"))
            .expect("create ref type directory");
        fs::write(&reference, "---\nid: report\ntitle: Existing\n---\n")
            .expect("write reference note");

        let plan = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("Different"),
        )
        .expect("an existing id should reserve the candidate");

        assert_eq!(plan.stem, "report_2");
        assert_eq!(plan.renamed_from.expect("renamed").occupant, reference);
    }

    #[test]
    fn default_target_chains_to_3_when_2_is_taken() {
        let temp = TempDir::new("chain");
        for stem in ["report", "report_2"] {
            let occupant = temp.path.join(format!("xlib/chat/{stem}.pdf"));
            fs::create_dir_all(occupant.parent().expect("parent"))
                .expect("create parent");
            fs::write(&occupant, b"existing").expect("write occupant");
        }
        let plan = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("Different"),
        )
        .expect("chain to _3");
        assert_eq!(plan.stem, "report_3");
        assert_eq!(plan.target, temp.path.join("xlib/chat/report_3.pdf"));
    }

    #[test]
    fn default_target_same_intake_refuses_then_overwrites_with_force() {
        let temp = TempDir::new("same-intake");
        let target = temp.path.join("xlib/chat/report.pdf");
        fs::create_dir_all(target.parent().expect("parent"))
            .expect("create parent");
        write_stamped_pdf(&target, "Report");

        let error = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("Report"),
        )
        .expect_err("same intake must refuse without force");
        let message = error.to_string();
        assert!(message.contains("already queued"), "{message}");
        assert!(message.contains("-f"), "{message}");
        assert!(message.contains("-L"), "{message}");

        let plan = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            true,
            &title_identity("Report"),
        )
        .expect("same intake overwrites with force");
        assert_eq!(plan.stem, "report");
        assert_eq!(plan.target, target);
        assert_eq!(plan.renamed_from, None);
    }

    #[test]
    fn default_target_same_library_refuses_with_and_without_force() {
        for force in [false, true] {
            let temp = TempDir::new(&format!("same-lib-{force}"));
            let library = temp.path.join("lib/chat/report.pdf");
            fs::create_dir_all(library.parent().expect("parent"))
                .expect("create parent");
            write_stamped_pdf(&library, "Report");

            let error = plan_default_target(
                &config(&temp.path),
                OsStr::new("report"),
                "chat",
                force,
                &title_identity("Report"),
            )
            .expect_err("same library must refuse");
            let message = error.to_string();
            assert!(message.contains("already captured"), "{message}");
            assert!(message.contains("Report"), "{message}");
            assert!(message.contains("-L"), "{message}");
            assert!(message.contains("-N <name>"), "{message}");
        }
    }

    #[test]
    fn default_target_different_library_suffixes() {
        let temp = TempDir::new("diff-lib");
        let library = temp.path.join("lib/chat/report.pdf");
        fs::create_dir_all(library.parent().expect("parent"))
            .expect("create parent");
        write_stamped_pdf(&library, "Archived Report");

        let plan = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("Report"),
        )
        .expect("different library suffixes");
        assert_eq!(plan.stem, "report_2");
    }

    #[test]
    fn default_target_does_not_skip_past_same_at_2() {
        let temp = TempDir::new("same-at-2");
        let different = temp.path.join("xlib/chat/report.pdf");
        fs::create_dir_all(different.parent().expect("parent"))
            .expect("create parent");
        fs::write(&different, b"existing").expect("write different");
        let same = temp.path.join("xlib/chat/report_2.pdf");
        write_stamped_pdf(&same, "Report");

        let error = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("Report"),
        )
        .expect_err("same at _2 must refuse");
        assert!(error.to_string().contains("already queued"), "{error}");
    }

    #[test]
    fn default_target_title_matches_marker_or_info_normalized() {
        let temp = TempDir::new("title-match");
        let target = temp.path.join("xlib/chat/report.pdf");
        fs::create_dir_all(target.parent().expect("parent"))
            .expect("create parent");
        write_stamped_pdf(&target, "The Real Title");
        // Whitespace and case are normalized.
        assert!(plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("  the   REAL title "),
        )
        .is_err());

        let info_temp = TempDir::new("title-info");
        let info_target = info_temp.path.join("xlib/chat/report.pdf");
        fs::create_dir_all(info_target.parent().expect("parent"))
            .expect("create parent");
        write_info_only_pdf(&info_target, "Info Title");
        assert!(plan_default_target(
            &config(&info_temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("info title"),
        )
        .is_err());
        // A different title suffixes instead.
        let plan = plan_default_target(
            &config(&info_temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &title_identity("Something Else"),
        )
        .expect("different title suffixes");
        assert_eq!(plan.stem, "report_2");
    }

    #[test]
    fn default_target_url_identity_matches_intake_or_ref_note() {
        use super::super::sources::RecordedSource;
        let temp = TempDir::new("url-identity");
        let config = config(&temp.path);
        let intake = temp.path.join("xlib/blogs/post.pdf");
        fs::create_dir_all(intake.parent().expect("parent"))
            .expect("create parent");
        fs::write(&intake, b"existing").expect("write intake");
        let recorded = vec![RecordedSource {
            dedupe_key: "https://example.com/post".to_string(),
            path: intake.clone(),
            is_ref_note: false,
            source_pdf: None,
            has_audio: false,
        }];
        let identity = DefaultTargetIdentity::Url {
            keys: vec!["https://example.com/post".to_string()],
            recorded: &recorded,
        };
        // Same URL at the base refuses without force.
        assert!(plan_default_target(
            &config,
            OsStr::new("post"),
            "blogs",
            false,
            &identity,
        )
        .is_err());
        // A different URL suffixes.
        let other = DefaultTargetIdentity::Url {
            keys: vec!["https://example.com/other".to_string()],
            recorded: &recorded,
        };
        let plan = plan_default_target(
            &config,
            OsStr::new("post"),
            "blogs",
            false,
            &other,
        )
        .expect("different URL suffixes");
        assert_eq!(plan.stem, "post_2");
    }

    #[test]
    fn default_target_cap_reports_no_free_name() {
        let temp = TempDir::new("cap");
        for index in 1..=999 {
            let stem = if index == 1 {
                "report".to_string()
            } else {
                format!("report_{index}")
            };
            let occupant = temp.path.join(format!("xlib/chat/{stem}.pdf"));
            fs::create_dir_all(occupant.parent().expect("parent"))
                .expect("create parent");
            fs::write(&occupant, b"x").expect("write occupant");
        }
        let error = plan_default_target(
            &config(&temp.path),
            OsStr::new("report"),
            "chat",
            false,
            &always_different(),
        )
        .expect_err("cap must fail");
        assert!(
            error
                .to_string()
                .contains("no free default filename for report"),
            "{error}"
        );
    }

    #[test]
    fn exact_output_keeps_nested_path_and_filename() {
        let temp = TempDir::new("exact-nested");
        let output = temp.path.join("xlib/books/deep/custom-name.pdf");

        let plan = plan_exact_output(&config(&temp.path), &output, false)
            .expect("plan");

        assert_eq!(plan.target, output);
        assert_eq!(
            plan.sidecar,
            temp.path.join("xlib/books/deep/custom-name.md")
        );
        assert_eq!(
            intake_destination(&plan),
            temp.path.join("lib/books/deep/custom-name.pdf")
        );
    }

    #[test]
    fn exact_output_accepts_uppercase_pdf_extension() {
        let temp = TempDir::new("exact-uppercase");
        let output = temp.path.join("out/Report.PDF");

        let plan = plan_exact_output(&config(&temp.path), &output, false)
            .expect("plan");

        assert_eq!(plan.target, output);
        assert_eq!(plan.workflow, TargetWorkflow::External);
    }

    #[test]
    fn exact_output_resolves_relative_and_tilde_paths() {
        let cwd = Path::new("/tmp/bob-cli-create-cwd");
        assert_eq!(
            resolve_exact_output_path_from(Path::new("nested/out.pdf"), cwd),
            PathBuf::from("/tmp/bob-cli-create-cwd/nested/out.pdf")
        );
        assert_eq!(
            resolve_exact_output_path_from(Path::new("./a/../b.pdf"), cwd),
            PathBuf::from("/tmp/bob-cli-create-cwd/b.pdf")
        );
        assert_eq!(
            resolve_exact_output_path_from(Path::new("~/vault/out.pdf"), cwd),
            bob_env::home_dir().join("vault/out.pdf")
        );
        assert_eq!(
            resolve_exact_output_path_from(Path::new("~"), cwd),
            bob_env::home_dir()
        );
    }

    #[test]
    fn exact_output_rejects_non_pdf_paths() {
        let temp = TempDir::new("exact-invalid");
        let config = config(&temp.path);

        for output in [
            temp.path.join("out/report.txt"),
            temp.path.join("out/report.pdf.md"),
            temp.path.join("out"),
            PathBuf::new(),
        ] {
            let error = plan_exact_output(&config, &output, false)
                .expect_err("must reject non-PDF output");
            let message = error.to_string();
            assert!(
                message.contains(".pdf")
                    || message.contains("nonempty filename"),
                "output {}: {message}",
                output.display()
            );
        }
    }

    #[test]
    fn exact_output_does_not_treat_sibling_prefix_as_managed() {
        let temp = TempDir::new("exact-prefix");
        let output = temp.path.join("xlib-extra/report.pdf");

        let plan = plan_exact_output(&config(&temp.path), &output, false)
            .expect("plan");

        assert_eq!(plan.target, output);
        assert_eq!(plan.workflow, TargetWorkflow::External);
    }

    #[test]
    fn exact_output_classifies_direct_library_target() {
        let temp = TempDir::new("exact-library");
        let output = temp.path.join("lib/chat/report.pdf");

        let plan = plan_exact_output(&config(&temp.path), &output, false)
            .expect("plan");

        assert_eq!(plan.target, output);
        assert_eq!(plan.workflow, TargetWorkflow::Library);
    }

    #[test]
    fn exact_library_target_requires_force_and_skips_mirrored_check() {
        let temp = TempDir::new("exact-library-force");
        let output = temp.path.join("lib/chat/report.pdf");
        fs::create_dir_all(output.parent().expect("output parent"))
            .expect("create library parent");
        fs::write(&output, b"existing").expect("write library pdf");

        let error = plan_exact_output(&config(&temp.path), &output, false)
            .expect_err("must require force");
        assert!(error.to_string().contains("--force"), "{error}");

        let plan = plan_exact_output(&config(&temp.path), &output, true)
            .expect("forced");
        assert_eq!(plan.workflow, TargetWorkflow::Library);
    }

    #[test]
    fn exact_intake_still_refuses_mirrored_library_pdf_with_force() {
        let temp = TempDir::new("exact-intake-library");
        let output = temp.path.join("xlib/papers/deep/report.pdf");
        let library_destination = temp.path.join("lib/papers/deep/report.pdf");
        fs::create_dir_all(
            library_destination
                .parent()
                .expect("library destination parent"),
        )
        .expect("create library destination parent");
        fs::write(&library_destination, b"existing")
            .expect("write library destination");

        let error = plan_exact_output(&config(&temp.path), &output, true)
            .expect_err("must refuse archived library destination");
        let message = error.to_string();
        assert!(
            message.contains("library destination already exists"),
            "{message}"
        );
        assert!(message.contains("xlib/papers/deep/report.pdf"), "{message}");
        assert!(message.contains("lib/papers/deep/report.pdf"), "{message}");
    }

    #[test]
    fn exact_intake_refuses_mirrored_library_sidecar() {
        let temp = TempDir::new("exact-intake-sidecar");
        let output = temp.path.join("xlib/papers/deep/report.pdf");
        let library_sidecar = temp.path.join("lib/papers/deep/report.md");
        fs::create_dir_all(library_sidecar.parent().expect("sidecar parent"))
            .expect("create sidecar parent");
        fs::write(&library_sidecar, "# Sidecar\n").expect("write sidecar");

        let error = plan_exact_output(&config(&temp.path), &output, false)
            .expect_err("must refuse archived library sidecar");
        let message = error.to_string();
        assert!(message.contains("library destination sidecar"), "{message}");
        assert!(message.contains("lib/papers/deep/report.md"), "{message}");
    }

    #[test]
    fn exact_output_refuses_same_stem_markdown_sidecar_even_with_force() {
        let temp = TempDir::new("exact-sidecar");
        let output = temp.path.join("out/custom.pdf");
        let sidecar = temp.path.join("out/custom.md");
        fs::create_dir_all(sidecar.parent().expect("sidecar parent"))
            .expect("create sidecar parent");
        fs::write(&sidecar, "# Sidecar\n").expect("write sidecar");

        let error = plan_exact_output(&config(&temp.path), &output, true)
            .expect_err("must refuse sidecar collision");
        assert!(error.to_string().contains("sidecar"), "{error}");
    }

    #[test]
    fn exact_external_target_does_not_invent_library_destination() {
        let temp = TempDir::new("exact-external");
        let output = temp.path.join("outside/custom.pdf");
        let unrelated_library = temp.path.join("lib/chat/report.pdf");
        fs::create_dir_all(unrelated_library.parent().expect("library parent"))
            .expect("create library parent");
        fs::write(&unrelated_library, b"existing")
            .expect("write unrelated library pdf");

        let plan = plan_exact_output(&config(&temp.path), &output, false)
            .expect("plan");

        assert_eq!(plan.target, output);
        assert_eq!(plan.workflow, TargetWorkflow::External);
    }

    #[test]
    fn normalize_lexically_drops_dot_and_parent_components() {
        assert_eq!(
            normalize_lexically(Path::new("/vault/xlib/../lib/a.pdf")),
            PathBuf::from("/vault/lib/a.pdf")
        );
        assert_eq!(
            normalize_lexically(Path::new("/vault/./xlib/chat/./a.pdf")),
            PathBuf::from("/vault/xlib/chat/a.pdf")
        );
        assert_eq!(
            normalize_lexically(Path::new("/../a.pdf")),
            PathBuf::from("/a.pdf")
        );
    }

    #[test]
    fn marker_rejects_wikilink_parent_and_unknown_status() {
        assert!(compose_marker(
            "ready",
            "[[obsidian_ref]]",
            "Report",
            None,
            &[]
        )
        .is_err());
        assert!(
            compose_marker("unknown", "obsidian_ref", "Report", None, &[])
                .is_err()
        );
    }

    #[test]
    fn marker_extras_insert_in_canonical_order_and_skip_empty() {
        let marker = compose_marker(
            "ready",
            "obsidian_ref",
            "Clipped Article",
            Some("clipped_article"),
            &[
                ("captured", MarkerValue::String("2026-10-01".to_string())),
                (
                    "source_url",
                    MarkerValue::String(
                        "https://example.com/article".to_string(),
                    ),
                ),
                (
                    FIELD_SOURCE_NOTE,
                    MarkerValue::String("zk/harbor_cranes".to_string()),
                ),
                ("author", MarkerValue::String(String::new())),
                ("published", MarkerValue::String("2026-04-27".to_string())),
                ("shared_at_seconds", MarkerValue::Number("83".to_string())),
                ("video_format", MarkerValue::String("short".to_string())),
                ("duration_seconds", MarkerValue::Number("45".to_string())),
            ],
        )
        .expect("marker");
        assert_eq!(
            marker,
            "- status: ready\n\
             - parent: obsidian_ref\n\
             - title: Clipped Article\n\
             - id: clipped_article\n\
             - source_url: https://example.com/article\n\
             - source_note: zk/harbor_cranes\n\
             - published: 2026-04-27\n\
             - duration_seconds: 45\n\
             - video_format: short\n\
             - shared_at_seconds: 83\n\
             - captured: 2026-10-01\n"
        );
        let parsed = parse_marker_with_normalization(&marker).expect("marker");
        assert_eq!(
            parsed.projection.get("source_url"),
            Some(&MarkerValue::String(
                "https://example.com/article".to_string()
            ))
        );
        assert!(!parsed.projection.contains_key("author"));
        assert_eq!(
            parsed.projection.get(FIELD_SOURCE_NOTE),
            Some(&MarkerValue::String("[[zk/harbor_cranes]]".to_string()))
        );
        assert!(is_standard_user_field(FIELD_SOURCE_NOTE));
        for key in ["duration_seconds", "video_format", "shared_at_seconds"] {
            assert!(is_standard_user_field(key), "{key}");
        }
        assert!(unknown_synced_fields(&parsed.projection).is_empty());
        let snapshot = projection_snapshot_json(&parsed.projection);
        assert_eq!(
            projection_from_snapshot_json(&snapshot).expect("base projection"),
            parsed.projection
        );
    }

    #[test]
    fn producer_extras_round_trip_as_quoted_strings_in_canonical_order() {
        let producer = crate::native::agent_producer::AgentProducer::validate(
            "true",
            Some("https://Example.com/Research.Final?Case=X#Summary"),
        )
        .expect("validated producer");
        let marker = compose_marker(
            "ready",
            "obsidian_ref",
            "Research report",
            None,
            &[
                (
                    FIELD_AGENT_URL,
                    MarkerValue::String(producer.url.expect("URL")),
                ),
                ("author", MarkerValue::String("By Bob".to_string())),
                (FIELD_AGENT, MarkerValue::String(producer.name)),
            ],
        )
        .expect("marker");
        assert!(!marker.contains("- source_note:"));
        let agent_position =
            marker.find("- agent: \"true\"").expect("quoted name");
        let url_position = marker.find("- agent_url: https://Example.com/Research.Final?Case=X#Summary")
            .expect("preserved URL spelling");
        let author_position = marker.find("- author: By Bob").expect("author");
        assert!(
            agent_position < url_position && url_position < author_position
        );

        let parsed =
            parse_marker_with_normalization(&marker).expect("parse marker");
        assert_eq!(
            parsed.projection.get(FIELD_AGENT),
            Some(&MarkerValue::String("true".to_string()))
        );
        assert_eq!(
            parsed.projection.get(FIELD_AGENT_URL),
            Some(&MarkerValue::String(
                "https://Example.com/Research.Final?Case=X#Summary".to_string()
            ))
        );
        assert!(is_standard_user_field(FIELD_AGENT));
        assert!(is_standard_user_field(FIELD_AGENT_URL));
        let base = projection_snapshot_json(&parsed.projection);
        assert_eq!(
            projection_from_snapshot_json(&base)
                .expect("round-trip marker base"),
            parsed.projection
        );
    }

    #[test]
    fn source_note_marker_requires_a_bare_route_without_suffix_or_fragment() {
        let marker = |source_note: &str| {
            format!(
                "- status: ready\n- parent: area\n- title: Snapshot\n- source_note: {source_note}\n"
            )
        };
        for invalid in [
            "[[zk/harbor_cranes]]",
            "zk/harbor_cranes.md",
            "zk/harbor_cranes#section",
            "zk/harbor_cranes|alias",
            "!zk/harbor_cranes",
        ] {
            let error = parse_marker_with_normalization(&marker(invalid))
                .expect_err("invalid source_note must be rejected");
            assert!(error.to_string().contains("source_note"), "{error}");
        }
    }

    #[test]
    fn marker_return_links_key_orders_after_captured_and_round_trips() {
        let marker = compose_marker(
            "ready",
            "obsidian_ref",
            "Report",
            None,
            &[
                ("captured", MarkerValue::String("2026-10-01".to_string())),
                ("return_links", MarkerValue::Bool(true)),
            ],
        )
        .expect("marker");
        assert_eq!(
            marker,
            "- status: ready\n\
             - parent: obsidian_ref\n\
             - title: Report\n\
             - captured: 2026-10-01\n\
             - return_links: true\n"
        );
        let parsed = parse_marker_with_normalization(&marker).expect("marker");
        assert_eq!(
            parsed.projection.get("return_links"),
            Some(&MarkerValue::Bool(true))
        );
        assert!(is_standard_user_field("return_links"));
        assert!(unknown_synced_fields(&parsed.projection).is_empty());
        assert_eq!(
            MarkerValue::Bool(true).as_frontmatter_value(),
            "true".to_string()
        );
    }

    #[test]
    fn marker_hidden_notes_key_orders_after_return_links_and_round_trips() {
        let marker = compose_marker(
            "ready",
            "obsidian_ref",
            "Report",
            None,
            &[
                ("captured", MarkerValue::String("2026-10-01".to_string())),
                ("return_links", MarkerValue::Bool(true)),
                (FIELD_HIDDEN_NOTES, MarkerValue::Number("3".to_string())),
            ],
        )
        .expect("marker");
        assert_eq!(
            marker,
            "- status: ready\n\
             - parent: obsidian_ref\n\
             - title: Report\n\
             - captured: 2026-10-01\n\
             - return_links: true\n\
             - hidden_notes: 3\n"
        );
        let parsed = parse_marker_with_normalization(&marker).expect("marker");
        assert_eq!(
            parsed.projection.get(FIELD_HIDDEN_NOTES),
            Some(&MarkerValue::Number("3".to_string()))
        );
        assert!(is_standard_user_field(FIELD_HIDDEN_NOTES));
        assert!(unknown_synced_fields(&parsed.projection).is_empty());
        assert_eq!(
            MarkerValue::Number("3".to_string()).as_frontmatter_value(),
            "3".to_string()
        );
    }

    #[test]
    fn stamp_install_embeds_marker_and_info_without_annots() {
        let temp = TempDir::new("stamp-install");
        let rendered = temp.path.join("render.pdf");
        write_minimal_pdf(&rendered, false);
        let target = temp.path.join("nested/dir/out.pdf");
        let marker = compose_marker(
            "ready",
            "obsidian_ref",
            "Clipped Article",
            Some("clipped_article"),
            &[
                (
                    "source_url",
                    MarkerValue::String(
                        "https://example.com/article".to_string(),
                    ),
                ),
                ("author", MarkerValue::String("Jane Doe".to_string())),
                ("published", MarkerValue::String("2026-04-27".to_string())),
                ("captured", MarkerValue::String("2026-10-01".to_string())),
            ],
        )
        .expect("marker");

        let pages = stamp_and_install(
            &rendered,
            &target,
            &marker,
            &PdfInfo {
                title: Some("Clipped Article".to_string()),
                author: Some("Jane Doe".to_string()),
            },
        )
        .expect("stamp and install");

        assert_eq!(pages, 1);
        assert_eq!(annotation_count(&target), 1);
        let stored = read_pdf_marker(&target).expect("read marker");
        assert_eq!(stored.contents, marker);
        assert_eq!(
            info_string(&target, b"Title").as_deref(),
            Some("Clipped Article")
        );
        assert_eq!(
            info_string(&target, b"Author").as_deref(),
            Some("Jane Doe")
        );
    }

    #[test]
    fn stamp_install_appends_when_annots_exist_and_sets_partial_info() {
        let temp = TempDir::new("stamp-install-annots");
        let rendered = temp.path.join("render.pdf");
        write_minimal_pdf(&rendered, true);
        let target = temp.path.join("out.pdf");
        let marker =
            compose_marker("ready", "obsidian_ref", "Title", None, &[])
                .expect("marker");

        let pages = stamp_and_install(
            &rendered,
            &target,
            &marker,
            &PdfInfo {
                title: Some("Title".to_string()),
                author: None,
            },
        )
        .expect("stamp and install");

        assert_eq!(pages, 1);
        assert_eq!(annotation_count(&target), 2);
        assert_eq!(info_string(&target, b"Title").as_deref(), Some("Title"));
        assert_eq!(info_string(&target, b"Author"), None);
    }

    #[test]
    fn stamp_install_without_info_leaves_trailer_info_absent() {
        let temp = TempDir::new("stamp-install-no-info");
        let rendered = temp.path.join("render.pdf");
        write_minimal_pdf(&rendered, false);
        let target = temp.path.join("out.pdf");
        let marker =
            compose_marker("ready", "obsidian_ref", "Title", None, &[])
                .expect("marker");

        stamp_and_install(&rendered, &target, &marker, &PdfInfo::default())
            .expect("stamp and install");

        let document = Document::load(&target).expect("load stamped PDF");
        assert!(document.trailer.get(b"Info").is_err());
    }

    #[test]
    fn stamp_and_install_keeps_obsidian_open_and_bob_ref_links() {
        let temp = TempDir::new("stamp-keep-links");
        let rendered = temp.path.join("render.pdf");
        let open_uri = "obsidian://open?vault=bob&file=notes%2Fhello.md";
        let ref_uri = "obsidian://bob-ref?src=web_article&id=abc123";
        write_pdf_with_uri_links(&rendered, &[open_uri, ref_uri]);
        let target = temp.path.join("out.pdf");
        let marker =
            compose_marker("ready", "obsidian_ref", "Title", None, &[])
                .expect("marker");

        stamp_and_install(&rendered, &target, &marker, &PdfInfo::default())
            .expect("stamp and install");

        let uris = annotation_uris(&target);
        assert!(
            uris.iter().any(|uri| uri == open_uri),
            "obsidian://open survived stamp: {uris:?}"
        );
        assert!(
            uris.iter().any(|uri| uri == ref_uri),
            "obsidian://bob-ref survived stamp: {uris:?}"
        );
    }
}
