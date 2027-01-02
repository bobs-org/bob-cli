//! Shared prepared full-scan planning and optimistic validation inputs.
//!
//! Human (`sync.rs`) and JSON (`scan_json.rs`) full scans share one owned
//! preparation result: ordered PDF discovery, one [`ScanContext`] (one
//! locator index plus one invocation date), parallel planning, annotation
//! finalization, preview-ID reservation, and collision checks. Planning
//! never prints and never executes; output and execution stay with the
//! callers. [`scan_apply`] runs this substrate outside the writer locks
//! and applies the result inside a bounded mutation window.
use super::*;

#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    static TEST_INVOCATION_DATE: Cell<Option<&'static str>> = const { Cell::new(None) };
    static TEST_INVOCATION_DATE_READS: Cell<usize> = const { Cell::new(0) };
    static XLIB_MEMBERSHIP_WALKS: Cell<usize> = const { Cell::new(0) };
}

/// Content fingerprint for one evidence file: existence plus, when present,
/// the full content hash. Existence and path membership are checked, never
/// only mtime/size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EvidenceFileState {
    pub(super) exists: bool,
    pub(super) sha256: Option<String>,
}

fn fingerprint_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn fingerprint_file(path: &Path) -> Result<EvidenceFileState> {
    match fs::metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(EvidenceFileState {
                exists: false,
                sha256: None,
            })
        }
        Err(error) => Err(CommandError::new(format!(
            "stat evidence file {}: {error}",
            path.display()
        ))),
        Ok(meta) if meta.is_dir() => {
            // TextBundle sidecars and asset folders are membership, not
            // file bytes. Nested files the planner reads (text.md, notes)
            // are tracked through their own paths.
            Ok(EvidenceFileState {
                exists: true,
                sha256: None,
            })
        }
        Ok(_) => match fs::read(path) {
            Ok(bytes) => Ok(EvidenceFileState {
                exists: true,
                sha256: Some(fingerprint_bytes(&bytes)),
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(EvidenceFileState {
                    exists: false,
                    sha256: None,
                })
            }
            Err(error) => Err(CommandError::new(format!(
                "read evidence file {}: {error}",
                path.display()
            ))),
        },
    }
}

fn track_file(
    file_states: &mut BTreeMap<PathBuf, EvidenceFileState>,
    path: PathBuf,
) -> Result<()> {
    if !file_states.contains_key(&path) {
        let state = fingerprint_file(&path)?;
        file_states.insert(path, state);
    }
    Ok(())
}

/// Pin one invocation date for every retry, rebuild, and recovery path.
/// `None` resolves the clock once; `Some` is reused verbatim.
fn pin_invocation_date(invocation_date: Option<String>) -> String {
    invocation_date.unwrap_or_else(scan_invocation_date)
}

fn scan_invocation_date() -> String {
    #[cfg(test)]
    {
        TEST_INVOCATION_DATE_READS.with(|reads| reads.set(reads.get() + 1));
        if let Some(date) = TEST_INVOCATION_DATE.with(|cell| cell.get()) {
            return date.to_string();
        }
    }
    current_local_date()
}

/// Validation evidence captured together with the bytes/index used for
/// planning.
///
/// Inventory (explicit trees, see [`capture_scan_evidence`]):
/// - PDF contents (planner's `source_pdf_sha256`, reused without reparsing)
/// - present/absent sidecars and source image/audio companions
/// - ref-note preimages
/// - target-note preimages (routed intents, routed writes, reading
///   destinations)
/// - parent/routing/config inputs (highlights config file)
/// - reading-task locator and ID-occupancy inputs (per-PDF candidates plus
///   the non-candidate index rest fingerprint, destination/archive contents)
/// - archive/capture metadata consulted by holds (`replaced_capture_hold`)
/// - library and xlib membership plus prospective destination absence
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ScanInputEvidence {
    pub(super) pdf_hashes: BTreeMap<PathBuf, String>,
    pub(super) file_states: BTreeMap<PathBuf, EvidenceFileState>,
    pub(super) lib_pdfs: Vec<PathBuf>,
    pub(super) xlib_members: Vec<PathBuf>,
    pub(super) intake_destinations: Vec<PathBuf>,
    /// Path → owning PDFs. Shared targets keep every owner. Vault Markdown
    /// is never assigned to every PDF.
    pub(super) owners: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    pub(super) markdown_paths: BTreeSet<PathBuf>,
    pub(super) source_store_paths: BTreeSet<PathBuf>,
    pub(super) candidates:
        BTreeMap<PathBuf, Vec<crate::native::ref_tasks::LocatedRefTask>>,
    pub(super) observations: BTreeMap<PathBuf, PlanDependencyObservations>,
    pub(super) index_rest_fingerprint: String,
    pub(super) planned_pdfs: Vec<PathBuf>,
}

/// Typed coherence result. Unlocked preparation converges through
/// [`settle_prepared_scan`]; the lock-window stale branch classifies with
/// the same type and refreshes outside the writer locks on the shared
/// invocation budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ScanChange {
    Unchanged,
    Refresh {
        pdfs: BTreeSet<PathBuf>,
        reason: String,
    },
    Rebuild {
        reason: String,
    },
    DestinationAsset {
        reason: String,
    },
}

/// One invocation-wide coherence allowance, carried with the prepared scan
/// so lock-window validation can continue the same bounded policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ScanRefreshBudget {
    pub(super) refreshes_remaining: u8,
    pub(super) full_rebuild_available: bool,
}

impl Default for ScanRefreshBudget {
    fn default() -> Self {
        Self {
            refreshes_remaining: 4,
            full_rebuild_available: true,
        }
    }
}

/// Owned shared preparation result for one full scan.
pub(super) struct PreparedFullScan {
    pub(super) config: Config,
    pub(super) invocation_date: String,
    pub(super) intake: Vec<IntakeMove>,
    pub(super) pdfs: Vec<PathBuf>,
    pub(super) plan_outcomes: Vec<ScanPlanOutcome>,
    pub(super) evidence: ScanInputEvidence,
    pub(super) refresh_budget: ScanRefreshBudget,
    pub(super) scope: ScanScope,
    /// Raw annotation candidates per PDF, retained before finalization so a
    /// later combined intake/library finalization can reset without
    /// duplicating intentions or retaining stale reservations.
    draft_annotation_candidates:
        BTreeMap<PathBuf, Vec<AnnotationTaskCandidate>>,
    /// Pre-finalization rendered bodies (body, stable note, action) per PDF,
    /// retained so [`reset_prepared_finalization`] can undo preview-ID
    /// patches and annotation insertions.
    draft_rendered: BTreeMap<PathBuf, (String, String, &'static str)>,
}

fn index_rest_fingerprint(ctx: &ScanContext) -> String {
    fingerprint_bytes(ctx.index.non_candidate_debug().as_bytes())
}

fn vault_rel_forward(config: &Config, path: &Path) -> String {
    path.strip_prefix(&config.bob_dir)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().replace('\\', "/"))
}

fn candidates_by_pdf(
    config: &Config,
    pdfs: &[PathBuf],
    ctx: &ScanContext,
) -> BTreeMap<PathBuf, Vec<crate::native::ref_tasks::LocatedRefTask>> {
    let mut candidates = BTreeMap::new();
    for pdf in pdfs {
        let rel = match super::io::ref_note_path(config, pdf) {
            Ok(note_path) => vault_rel_forward(config, &note_path),
            Err(_) => continue,
        };
        candidates.insert(pdf.clone(), ctx.index.candidates(&rel).to_vec());
    }
    candidates
}

fn add_owner(
    owners: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    path: &Path,
    pdf: &Path,
) {
    owners
        .entry(path.to_path_buf())
        .or_default()
        .insert(pdf.to_path_buf());
}

fn owners_for_path<'a>(
    owners: &'a BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    path: &Path,
) -> Option<&'a BTreeSet<PathBuf>> {
    let mut current = Some(path);
    while let Some(candidate) = current {
        if let Some(pdfs) = owners.get(candidate) {
            return Some(pdfs);
        }
        current = candidate.parent();
    }
    None
}

fn track_owned(
    file_states: &mut BTreeMap<PathBuf, EvidenceFileState>,
    owners: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    path: PathBuf,
    pdf: &Path,
) -> Result<()> {
    track_file(file_states, path.clone())?;
    add_owner(owners, &path, pdf);
    Ok(())
}

/// True when one PDF plan still needs a vault or PDF write.
///
/// Covers note/marker changes, missing or changed image assets
/// (`Copy` only; `None` means an already-present identical asset),
/// routed insertions whose identity is still absent
/// ([`intent_write_planned`]), reading-task `Insert`/`LineEdit`
/// (`NoWrite` alone is not work), annotation-task creations, and legacy
/// routed note writes. Already-present identical assets and `NoWrite`
/// reading actions never count.
pub(super) fn plan_has_actual_work(plan: &PdfSyncPlan) -> bool {
    if plan.stable_note_action != "none" || plan.marker_write_needed {
        return true;
    }
    if planned_image_asset_write_count(plan) > 0 {
        return true;
    }
    if plan.annotation_tasks_created > 0 {
        return true;
    }
    if planned_routed_note_write_count(plan) > 0 {
        return true;
    }
    for intent in &plan.routed_intents {
        if intent_write_planned(&intent.path, intent) {
            return true;
        }
    }
    if let Some(reading) = plan.reading_task_plan.as_ref() {
        match reading.action {
            ReadingTaskAction::Insert { .. }
            | ReadingTaskAction::BookBirth { .. }
            | ReadingTaskAction::LineEdit { .. } => return true,
            ReadingTaskAction::NoWrite => {}
        }
    }
    false
}

/// True when the prepared scan still needs any vault or PDF write.
/// Pending xlib intake is work even when the existing library is unchanged.
#[cfg(test)]
pub(super) fn prepared_scan_has_actual_work(
    prepared: &PreparedFullScan,
) -> bool {
    if !prepared.intake.is_empty() {
        return true;
    }
    prepared.plan_outcomes.iter().any(|outcome| match outcome {
        ScanPlanOutcome::Planned(plan) => plan_has_actual_work(plan),
        ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => true,
    })
}

/// True when the prepared scan must acquire writer locks. Pending intake
/// or a planned vault/PDF write needs the mutation window; per-PDF holds
/// and plan failures are reported on the lock-free path.
pub(super) fn prepared_scan_needs_mutation(
    prepared: &PreparedFullScan,
) -> bool {
    if !prepared.intake.is_empty() {
        return true;
    }
    prepared.plan_outcomes.iter().any(|outcome| match outcome {
        ScanPlanOutcome::Planned(plan) => plan_has_actual_work(plan),
        ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => false,
    })
}

pub(super) fn scan_inputs_changed_error(reason: &str) -> CommandError {
    CommandError::new(format!(
        "scan inputs changed during planning ({reason}); rerun bob ref scan"
    ))
    .with_code("inputs_changed")
}

pub(super) fn destination_asset_changed_error(reason: &str) -> CommandError {
    CommandError::new(format!(
        "scan inputs changed during planning ({reason}); rerun bob ref scan"
    ))
    .with_code("scan_failed")
}

/// Read-only assembly of equivalent unchanged write outcomes without calling
/// the mutation executor. Only `Planned` PDFs produce a write outcome
/// (`Written` with `none` actions and the plan's diagnostic counts), the
/// same shape the mutation executor emits. Plan-time holds and failures
/// stay on the plan outcomes so presenters and JSON assembly do not
/// double-count them as write holds or write failures.
pub(super) fn unchanged_write_outcomes_for(
    plan_outcomes: &[ScanPlanOutcome],
) -> Vec<ScanWriteOutcome> {
    plan_outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            ScanPlanOutcome::Planned(plan) => {
                Some(ScanWriteOutcome::Written(unchanged_report_for_plan(plan)))
            }
            ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => None,
        })
        .collect()
}

fn unchanged_report_for_plan(plan: &PdfSyncPlan) -> SyncWriteReport {
    let rendered = plan.rendered_highlights.as_ref();
    SyncWriteReport {
        note_action: "none",
        marker_action: "none",
        image_count: rendered.map(|value| value.image_count).unwrap_or(0),
        image_note_count: rendered
            .map(|value| value.image_note_count)
            .unwrap_or(0),
        image_notes_unresolved: rendered
            .map(|value| value.image_notes_unresolved.clone())
            .unwrap_or_default(),
        continuation_count: rendered
            .map(|value| value.continuation_count)
            .unwrap_or(0),
        dangling_continuations: rendered
            .map(|value| value.dangling_continuations.clone())
            .unwrap_or_default(),
        underlines_merged: rendered
            .map(|value| value.underlines_merged)
            .unwrap_or(0),
        standalone_underlines: rendered
            .map(|value| value.standalone_underlines.clone())
            .unwrap_or_default(),
        section_diagnostics: rendered
            .map(|value| value.section_diagnostics.clone())
            .unwrap_or_default(),
        section_count: rendered.map(|value| value.sections.len()).unwrap_or(0),
        image_assets_written: 0,
        image_assets_skipped: plan.image_assets.len(),
        routed_note_actions: 0,
        annotation_tasks_created: 0,
        annotation_tasks_skipped: plan.annotation_tasks_skipped,
        reading_created: None,
        reading_updated: None,
        marker_write: None,
    }
}

/// Reset finalized reservations so a later combined intake/library
/// finalization pass can rerun without duplicating intentions or retaining
/// stale preview IDs. Restores raw annotation candidates and
/// pre-finalization rendered bodies captured in [`prepare_from_inputs`].
pub(super) fn reset_prepared_finalization(prepared: &mut PreparedFullScan) {
    for outcome in &mut prepared.plan_outcomes {
        let ScanPlanOutcome::Planned(plan) = outcome else {
            continue;
        };
        if let Some(candidates) =
            prepared.draft_annotation_candidates.get(&plan.pdf).cloned()
        {
            plan.annotation_task_candidates = candidates;
        }
        plan.annotation_tasks_created = 0;
        plan.annotation_tasks_skipped = 0;
        plan.annotation_task_relation = None;
        plan.routed_task_note_writes.clear();
        plan.routed_intents.clear();
        plan.preview_block_id = None;
        if let Some((body, stable, action)) =
            prepared.draft_rendered.get(&plan.pdf).cloned()
        {
            plan.rendered_body = body;
            plan.stable_rendered_note = stable;
            plan.stable_note_action = action;
        }
    }
}

/// Return the complete typed change classification for a prepared scan.
/// The PDF subset lets unlocked and lock-window callers refresh only the
/// plans whose inputs changed.
pub(super) fn classify_prepared_scan(
    prepared: &PreparedFullScan,
) -> Result<ScanChange> {
    let fresh_ctx = ScanContext::build_on(
        &prepared.config,
        prepared.invocation_date.clone(),
    );
    let mut current = capture_scan_evidence(
        &prepared.config,
        &prepared.pdfs,
        &prepared.intake,
        &prepared.plan_outcomes,
        &fresh_ctx,
        &prepared.scope,
    )?;
    // Real comparison against the bytes used by each plan: the stored
    // `pdf_hashes` are the planner's read-time hashes (what each plan was
    // built from), while `current.pdf_hashes` would naively repopulate the
    // same old planner hashes for Planned outcomes. Re-hash the current
    // bytes on disk so a PDF edit after preparation invalidates instead of
    // comparing old hashes to themselves.
    refresh_evidence_pdf_hashes(&mut current)?;
    let dest_roots = dest_asset_roots(&prepared.config, &prepared.pdfs);
    Ok(classify_scan_change_with_plan_hashes(
        &prepared.evidence,
        &current,
        &prepared.config,
        &dest_roots,
        &[],
        false,
        &prepared.plan_outcomes,
    ))
}

fn dest_asset_roots(config: &Config, pdfs: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for pdf in pdfs {
        if let Ok(note_path) = super::io::ref_note_path(config, pdf)
            && let Ok(assets_dir) = ref_note_assets_dir(&note_path)
        {
            roots.push(assets_dir);
        }
    }
    roots
}

fn is_dest_asset_path(path: &Path, dest_roots: &[PathBuf]) -> bool {
    dest_roots
        .iter()
        .any(|root| path == root || path.starts_with(root))
}

fn file_mismatch_reason(
    path: &Path,
    kind: &str,
    dest_roots: &[PathBuf],
) -> String {
    if is_dest_asset_path(path, dest_roots) {
        format!("destination asset changed: {}", path.display())
    } else {
        format!("input {kind}: {}", path.display())
    }
}

fn is_intake_dest(path: &Path, intake: &[IntakeMove]) -> bool {
    intake.iter().any(|item| {
        item.destination == path
            || item.companions.iter().any(|(_, dest)| dest == path)
    })
}

fn is_under(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

fn is_root_markdown(config: &Config, path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        && path.parent() == Some(config.bob_dir.as_path())
}

fn is_source_store_path(config: &Config, path: &Path) -> bool {
    is_under(path, &config.bob_dir.join(super::source_store::STORE_ROOT))
}

fn collect_link_markdown_paths(
    root: &Path,
    directory: &Path,
    paths: &mut Vec<PathBuf>,
    skip_root: Option<&Path>,
) -> Result<()> {
    let entries = fs::read_dir(directory).map_err(|error| {
        CommandError::new(format!(
            "scan vault Markdown {}: {error}",
            directory.display()
        ))
    })?;
    let mut entries = entries
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| {
            CommandError::new(format!(
                "scan vault Markdown {}: {error}",
                directory.display()
            ))
        })?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| {
            CommandError::new(format!(
                "stat vault Markdown {}: {error}",
                path.display()
            ))
        })?;
        if file_type.is_dir() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with('.'))
            {
                continue;
            }
            if skip_root
                .is_some_and(|skip| path == skip || path.starts_with(skip))
            {
                continue;
            }
            collect_link_markdown_paths(root, &path, paths, skip_root)?;
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            && let Ok(relative) = path.strip_prefix(root)
        {
            paths.push(relative.to_path_buf());
        }
    }
    Ok(())
}

fn xlib_relative(config: &Config) -> PathBuf {
    config
        .xlib_dir
        .strip_prefix(&config.bob_dir)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| PathBuf::from("xlib"))
}

fn path_is_under_xlib(config: &Config, relative: &Path) -> bool {
    let xlib = xlib_relative(config);
    relative == xlib.as_path() || relative.starts_with(&xlib)
}

fn markdown_warning_is_under_xlib(config: &Config, warning: &str) -> bool {
    let prefix = crate::native::capture_dependency_tasks::display_path(
        &xlib_relative(config),
    );
    warning.contains(&format!(" {prefix}/"))
        || warning.contains(&format!(" {prefix}:"))
}

/// Union of Markdown paths planning and finalization actually read:
/// `vault_note_paths` plus the `vault_links` walker (dot-directories only).
/// Errors propagate so an unreadable tree cannot look unchanged.
/// Scoped scans skip `xlib/`: intake is outside the selected-PDF contract
/// and an unreadable queue must not fail the save path.
fn collect_coherence_markdown_paths(
    config: &Config,
    scope: &ScanScope,
) -> Result<Vec<PathBuf>> {
    let skip_xlib = scope.is_scoped();
    let (dep_paths, warnings) =
        crate::native::capture_dependency_tasks::vault_note_paths(
            &config.bob_dir,
        );
    let warnings = if skip_xlib {
        warnings
            .into_iter()
            .filter(|warning| !markdown_warning_is_under_xlib(config, warning))
            .collect::<Vec<_>>()
    } else {
        warnings
    };
    if !warnings.is_empty() {
        return Err(CommandError::new(format!(
            "scan vault Markdown enumeration: {}",
            warnings.join("; ")
        )));
    }
    let mut link_paths = Vec::new();
    if config.bob_dir.is_dir() {
        collect_link_markdown_paths(
            &config.bob_dir,
            &config.bob_dir,
            &mut link_paths,
            skip_xlib.then_some(config.xlib_dir.as_path()),
        )?;
    }
    let mut all = dep_paths.into_iter().collect::<BTreeSet<_>>();
    all.extend(link_paths);
    if skip_xlib {
        all.retain(|relative| !path_is_under_xlib(config, relative));
    }
    Ok(all.into_iter().collect())
}

fn snapshot_source_store_states(
    config: &Config,
) -> Result<BTreeMap<PathBuf, EvidenceFileState>> {
    let mut states = BTreeMap::new();
    let root = config.bob_dir.join(super::source_store::STORE_ROOT);
    track_tree_contents(&mut states, &root, "source store")?;
    Ok(states)
}

fn first_reason(reasons: &[String], fallback: &str) -> String {
    reasons
        .iter()
        .min()
        .cloned()
        .unwrap_or_else(|| fallback.to_string())
}

fn classify_scan_change(
    old: &ScanInputEvidence,
    new: &ScanInputEvidence,
    config: &Config,
    dest_roots: &[PathBuf],
    intake: &[IntakeMove],
    allow_intake_dest_adds: bool,
) -> ScanChange {
    let mut dest_reasons = Vec::new();
    let mut global_reasons = Vec::new();
    let mut refresh_pdfs = BTreeSet::new();
    let mut refresh_reasons = Vec::new();
    let mut finalization_reasons = Vec::new();

    if old.lib_pdfs != new.lib_pdfs {
        global_reasons.push("library membership changed".to_string());
    }
    if old.xlib_members != new.xlib_members {
        global_reasons.push("xlib membership changed".to_string());
    }
    if old.planned_pdfs != new.planned_pdfs {
        global_reasons.push(
            "planned PDF list does not match snapshot membership".to_string(),
        );
    }
    if old.intake_destinations != new.intake_destinations {
        global_reasons.push("intake destinations changed".to_string());
    }
    if old.markdown_paths != new.markdown_paths {
        global_reasons.push("Markdown membership changed".to_string());
    }
    if old.source_store_paths != new.source_store_paths {
        global_reasons.push("source-store membership changed".to_string());
    }

    let config_path = super::bob_config::config_path();
    match (
        old.file_states.get(&config_path),
        new.file_states.get(&config_path),
    ) {
        (Some(before), Some(after)) if before != after => {
            global_reasons.push("config changed".to_string());
        }
        (None, Some(_)) | (Some(_), None) => {
            global_reasons.push("config changed".to_string());
        }
        _ => {}
    }

    if old.index_rest_fingerprint != new.index_rest_fingerprint {
        finalization_reasons.push("reading-task locator changed".to_string());
    }

    let pdfs: BTreeSet<&PathBuf> = old
        .planned_pdfs
        .iter()
        .chain(new.planned_pdfs.iter())
        .collect();
    for pdf in pdfs {
        let before = old.candidates.get(pdf);
        let after = new.candidates.get(pdf);
        if before != after {
            refresh_pdfs.insert(pdf.clone());
            refresh_reasons.push(format!(
                "reading-task candidates changed: {}",
                pdf.display()
            ));
        }
    }

    for pdf in old.pdf_hashes.keys().chain(new.pdf_hashes.keys()) {
        if old.pdf_hashes.get(pdf) != new.pdf_hashes.get(pdf) {
            refresh_pdfs.insert(pdf.clone());
            refresh_reasons
                .push(format!("PDF contents changed: {}", pdf.display()));
        }
    }

    let mut diffs: Vec<(&Path, &str, bool)> = Vec::new();
    for (path, old_state) in &old.file_states {
        match new.file_states.get(path) {
            Some(new_state) if new_state == old_state => {}
            Some(new_state) => {
                diffs.push((path, "changed", new_state.exists));
            }
            None => diffs.push((path, "removed", false)),
        }
    }
    for (path, new_state) in &new.file_states {
        if old.file_states.contains_key(path) {
            continue;
        }
        if !new_state.exists {
            continue;
        }
        if allow_intake_dest_adds && is_intake_dest(path, intake) {
            continue;
        }
        diffs.push((path, "added", new_state.exists));
    }
    diffs.sort_by(|left, right| left.0.cmp(right.0).then(left.1.cmp(right.1)));

    let vault_link_consumers = old
        .observations
        .iter()
        .filter(|(_, obs)| obs.consulted_vault_links)
        .map(|(pdf, _)| pdf.clone())
        .collect::<BTreeSet<_>>();
    let lineage_consumers = old
        .observations
        .iter()
        .filter(|(_, obs)| obs.consulted_lineage)
        .map(|(pdf, _)| pdf.clone())
        .collect::<BTreeSet<_>>();
    let parent_consumers = old
        .observations
        .iter()
        .filter(|(_, obs)| obs.consulted_parent_targets)
        .map(|(pdf, _)| pdf.clone())
        .collect::<BTreeSet<_>>();
    let incomplete_failures = old
        .observations
        .iter()
        .filter(|(_, obs)| !obs.complete)
        .map(|(pdf, _)| pdf.clone())
        .collect::<BTreeSet<_>>();

    for (path, kind, _) in diffs {
        let reason = file_mismatch_reason(path, kind, dest_roots);
        if is_dest_asset_path(path, dest_roots) {
            dest_reasons.push(reason);
            continue;
        }
        if path == config_path.as_path() {
            continue;
        }
        if is_source_store_path(config, path)
            || old.source_store_paths.contains(path)
            || new.source_store_paths.contains(path)
        {
            global_reasons.push(reason);
            continue;
        }
        if is_under(path, &config.ref_dir) {
            global_reasons.push(reason);
            continue;
        }
        let markdown_content = old.markdown_paths.contains(path)
            && new.markdown_paths.contains(path)
            && kind == "changed";
        if markdown_content {
            let mut selected = BTreeSet::new();
            if let Some(owners) = owners_for_path(&old.owners, path) {
                selected.extend(owners.iter().cloned());
            }
            selected.extend(vault_link_consumers.iter().cloned());
            selected.extend(lineage_consumers.iter().cloned());
            if is_root_markdown(config, path) {
                selected.extend(parent_consumers.iter().cloned());
            }
            selected.extend(incomplete_failures.iter().cloned());
            if selected.is_empty() {
                finalization_reasons.push(reason);
            } else {
                refresh_pdfs.extend(selected);
                refresh_reasons.push(reason);
            }
            continue;
        }
        if let Some(owners) = owners_for_path(&old.owners, path) {
            refresh_pdfs.extend(owners.iter().cloned());
            refresh_reasons.push(reason);
            continue;
        }
        if let Some(owners) = owners_for_path(&new.owners, path) {
            refresh_pdfs.extend(owners.iter().cloned());
            refresh_reasons.push(reason);
            continue;
        }
        if old.markdown_paths.contains(path)
            || new.markdown_paths.contains(path)
        {
            global_reasons.push(reason);
            continue;
        }
        global_reasons.push(reason);
    }

    if !incomplete_failures.is_empty()
        && (!finalization_reasons.is_empty()
            || old.markdown_paths != new.markdown_paths
            || old.index_rest_fingerprint != new.index_rest_fingerprint)
    {
        refresh_pdfs.extend(incomplete_failures);
        if refresh_reasons.is_empty() {
            refresh_reasons.push(first_reason(
                &finalization_reasons,
                "reading-task locator changed",
            ));
        }
    }

    if let Some(reason) = dest_reasons.into_iter().min() {
        return ScanChange::DestinationAsset { reason };
    }
    if !global_reasons.is_empty() {
        return ScanChange::Rebuild {
            reason: first_reason(&global_reasons, "inputs changed"),
        };
    }
    if !refresh_pdfs.is_empty() {
        return ScanChange::Refresh {
            pdfs: refresh_pdfs,
            reason: first_reason(&refresh_reasons, "inputs changed"),
        };
    }
    if !finalization_reasons.is_empty() {
        return ScanChange::Refresh {
            pdfs: BTreeSet::new(),
            reason: first_reason(&finalization_reasons, "inputs changed"),
        };
    }
    ScanChange::Unchanged
}

/// Add a plan whose parsed PDF bytes no longer match the current disk hash.
/// This catches an edit that happened during parsing even if the bytes later
/// returned to the pre-planning snapshot; destination and global precedence
/// from the ordinary classifier remains authoritative.
fn classify_scan_change_with_plan_hashes(
    old: &ScanInputEvidence,
    new: &ScanInputEvidence,
    config: &Config,
    dest_roots: &[PathBuf],
    intake: &[IntakeMove],
    allow_intake_dest_adds: bool,
    outcomes: &[ScanPlanOutcome],
) -> ScanChange {
    let change = classify_scan_change(
        old,
        new,
        config,
        dest_roots,
        intake,
        allow_intake_dest_adds,
    );
    let stale_plans = outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            ScanPlanOutcome::Planned(plan)
                if new.pdf_hashes.get(&plan.pdf)
                    != Some(&plan.marker.source_pdf_sha256) =>
            {
                Some(plan.pdf.clone())
            }
            ScanPlanOutcome::Planned(_)
            | ScanPlanOutcome::Held(_)
            | ScanPlanOutcome::Failed(_) => None,
        })
        .collect::<BTreeSet<_>>();
    if stale_plans.is_empty() {
        return change;
    }
    let reason = format!(
        "PDF changed while planning: {}",
        stale_plans
            .iter()
            .map(|pdf| pdf.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    match change {
        ScanChange::Unchanged => ScanChange::Refresh {
            pdfs: stale_plans,
            reason,
        },
        ScanChange::Refresh {
            mut pdfs,
            reason: existing_reason,
        } => {
            pdfs.extend(stale_plans);
            ScanChange::Refresh {
                pdfs,
                reason: reason.min(existing_reason),
            }
        }
        change @ (ScanChange::Rebuild { .. }
        | ScanChange::DestinationAsset { .. }) => change,
    }
}

/// Compare a pre-planning snapshot to post-planning evidence.
///
/// Post evidence tracks additional absent (`exists: false`) paths the
/// planner names; those are not creations. Newly present files that the
/// snapshot missed — including `text.markdown`, nested assets, and dest
/// copies — are stale. Intake destinations that were absent before a
/// move are expected and skipped.
#[cfg(test)]
fn read_set_changed(
    pre: &BTreeMap<PathBuf, EvidenceFileState>,
    post: &BTreeMap<PathBuf, EvidenceFileState>,
    intake: &[IntakeMove],
    dest_roots: &[PathBuf],
) -> Option<String> {
    for (path, old) in pre {
        match post.get(path) {
            Some(new) if new == old => {}
            Some(_) => {
                return Some(file_mismatch_reason(path, "changed", dest_roots));
            }
            None => {
                return Some(file_mismatch_reason(path, "removed", dest_roots));
            }
        }
    }
    for (path, new) in post {
        if pre.contains_key(path) || !new.exists {
            continue;
        }
        let was_intake_dest = intake.iter().any(|item| {
            item.destination == *path
                || item.companions.iter().any(|(_, dest)| dest == path)
        });
        if !was_intake_dest {
            return Some(file_mismatch_reason(path, "added", dest_roots));
        }
    }
    None
}

fn pdfs_only(members: &[PathBuf]) -> Vec<PathBuf> {
    let mut pdfs = members
        .iter()
        .filter(|path| is_pdf_path(path))
        .cloned()
        .collect::<Vec<_>>();
    pdfs.sort();
    pdfs
}

fn missing_library_error(config: &Config) -> CommandError {
    CommandError::new(format!(
        "library directory does not exist or is not a directory: {}",
        config.lib_dir.display()
    ))
}

/// Derive the planned PDF list from the membership snapshot so discovery
/// and the pre-planning read-set are the same enumeration. Audio members
/// stay on the membership lists and never enter `pdfs`.
fn planned_pdfs_from_membership(
    config: &Config,
    options: SyncOptions,
    intake: &[IntakeMove],
    lib_members: &[PathBuf],
    xlib_members: &[PathBuf],
) -> Result<Vec<PathBuf>> {
    let lib_pdfs = pdfs_only(lib_members);
    let xlib_pdfs = pdfs_only(xlib_members);
    if options.dry_run {
        if config.lib_dir.is_dir() {
            let mut paths = lib_pdfs;
            paths.extend(xlib_pdfs);
            paths.sort();
            return Ok(paths);
        }
        if !config.xlib_dir.is_dir() {
            return Err(missing_library_error(config));
        }
        return Ok(xlib_pdfs);
    }
    if config.lib_dir.is_dir() {
        return Ok(lib_pdfs);
    }
    if intake.is_empty() {
        return Err(missing_library_error(config));
    }
    Ok(Vec::new())
}

/// Ordered shared preparation from intake plus a coherent pre-planning
/// read-set snapshot. Library/xlib discovery is that snapshot: the planned
/// PDF list is the PDF subset of the same membership enumeration.
///
/// `invocation_date` pins one date across retries; pass `None` for a fresh
/// scan and `Some(date)` to rebuild under the same date. Never prints and
/// never executes vault or PDF writes. Finalization order is canonical
/// (annotation tasks, then preview IDs) for both human and JSON paths.
pub(super) fn prepare_from_inputs(
    config: &Config,
    options: SyncOptions,
    jobs: usize,
    intake: Vec<IntakeMove>,
    invocation_date: Option<String>,
    refresh_budget: ScanRefreshBudget,
    scope: ScanScope,
) -> Result<PreparedFullScan> {
    let attempt = prepare_from_inputs_once(
        config,
        options.clone(),
        jobs,
        intake,
        invocation_date,
        refresh_budget,
        scope,
    )?;
    let PreparationAttempt {
        mut prepared,
        observed,
        change,
    } = attempt;
    if change == ScanChange::Unchanged {
        prepared.evidence = observed;
    }
    settle_prepared_scan(prepared, change, options, jobs)
}

struct PreparationAttempt {
    prepared: PreparedFullScan,
    observed: ScanInputEvidence,
    change: ScanChange,
}

/// One full initial plan. Coherence mismatches are returned alongside the
/// provisional drafts so the caller can refresh just affected PDFs.
fn prepare_from_inputs_once(
    config: &Config,
    options: SyncOptions,
    jobs: usize,
    intake: Vec<IntakeMove>,
    invocation_date: Option<String>,
    refresh_budget: ScanRefreshBudget,
    scope: ScanScope,
) -> Result<PreparationAttempt> {
    // Scoped runs plan, lock, and write only the named library PDFs.
    // Membership is the selected PDFs (stat only): xlib is never walked,
    // intake stays empty, and unselected PDFs' bytes are never opened or
    // hashed. Output-collision validation still catches a selected PDF
    // whose ref note collides with another library PDF by listing lib/
    // names (no byte reads).
    if let ScanScope::Pdfs(selected) = &scope {
        return prepare_scoped_from_inputs_once(
            config,
            options.clone(),
            jobs,
            selected.clone(),
            invocation_date,
            refresh_budget,
            scope,
        );
    }
    // Membership snapshot is discovery. A PDF that arrives after this
    // enumeration cannot sit in both pre/post snapshots while missing
    // from the planned list.
    let pre_lib = collect_lib_membership(config)?;
    let pre_xlib = collect_xlib_membership(config)?;
    let pdfs = planned_pdfs_from_membership(
        config,
        options.clone(),
        &intake,
        &pre_lib,
        &pre_xlib,
    )?;
    // Prospective output check for the combined intake/library set before
    // any planning: two queued PDFs (or a queued and an existing PDF) that
    // map to the same ref note must fail here, matching dry-run, without
    // moving anything. The mutation-window recheck covers races where a
    // colliding PDF arrives after this point. Dry runs already list xlib
    // sources in `pdfs`, so adding prospective lib destinations would
    // double-count the same logical PDFs; only write mode needs the
    // combined set here.
    {
        if options.dry_run {
            validate_output_collisions(config, &pdfs)?;
        } else {
            let mut combined = pdfs.clone();
            combined.extend(intake_affected_pdfs(&intake));
            combined.sort();
            combined.dedup();
            validate_output_collisions(config, &combined)?;
        }
    }
    // Coherent optimistic read set: snapshot membership and every input
    // the planner may read — both TextBundle text filenames, present or
    // absent sidecars, nested source assets, dest asset trees, image-note
    // source files named in those sidecars, audio companions, archive
    // metadata, vault Markdown, source store, and config — before the pure
    // planning pass. Compared after planning; a source mismatch is a stale
    // read that the bounded retry rebuilds, and a dest-asset mismatch fails
    // closed because overwrite protection cannot restore.
    let mut pre_evidence =
        capture_pre_scan_evidence(config, &pdfs, &intake, &scope)?;
    scan_test::pause("after_snapshot");
    let ctx = match invocation_date {
        Some(invocation_date) => ScanContext::build_on(config, invocation_date),
        None => ScanContext::build(config),
    };
    pre_evidence.candidates = candidates_by_pdf(config, &pdfs, &ctx);
    pre_evidence.index_rest_fingerprint = index_rest_fingerprint(&ctx);
    let invocation_date = ctx.invocation_date.clone();
    let mut plan_outcomes =
        plan_pdfs(config, &pdfs, options.clone(), jobs, &ctx);
    let mut drafts_candidates: BTreeMap<PathBuf, Vec<AnnotationTaskCandidate>> =
        BTreeMap::new();
    let mut drafts_rendered: BTreeMap<PathBuf, (String, String, &'static str)> =
        BTreeMap::new();
    for outcome in &plan_outcomes {
        if let ScanPlanOutcome::Planned(plan) = outcome {
            drafts_candidates.insert(
                plan.pdf.clone(),
                plan.annotation_task_candidates.clone(),
            );
            drafts_rendered.insert(
                plan.pdf.clone(),
                (
                    plan.rendered_body.clone(),
                    plan.stable_rendered_note.clone(),
                    plan.stable_note_action,
                ),
            );
        }
    }
    {
        let mut plans_to_finalize = plan_outcomes
            .iter_mut()
            .filter_map(|outcome| match outcome {
                ScanPlanOutcome::Planned(plan) => Some(plan.as_mut()),
                ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => None,
            })
            .collect::<Vec<_>>();
        finalize_annotation_task_plans(config, &mut plans_to_finalize, &ctx)?;
        reserve_preview_ids(config, &mut plans_to_finalize, &ctx)?;
    }
    // Private test seam: mutate sidecar/ref/config/parent inputs after
    // their reads but before evidence capture. Production builds compile
    // this into a no-op; tests use the handshake to plant same-length
    // edits or newly created inputs that the old plan did not select.
    scan_test::pause("before_evidence");
    let mut evidence = capture_scan_evidence(
        config,
        &pdfs,
        &intake,
        &plan_outcomes,
        &ctx,
        &scope,
    )?;
    let fresh_ctx = ScanContext::build_on(config, invocation_date.clone());
    evidence.candidates = candidates_by_pdf(config, &pdfs, &fresh_ctx);
    evidence.index_rest_fingerprint = index_rest_fingerprint(&fresh_ctx);
    evidence.planned_pdfs = planned_pdfs_from_membership(
        config,
        options,
        &intake,
        &evidence.lib_pdfs,
        &evidence.xlib_members,
    )?;
    refresh_evidence_pdf_hashes(&mut evidence)?;
    complete_comparison_evidence(&pre_evidence, &mut evidence)?;
    // Planning can discover routed targets, parent/link reads, and lineage
    // consumers that the conservative pre-plan snapshot could not name.
    // Keep those owners and observations attached to the old byte baseline
    // so a concurrent Markdown edit selects every affected plan.
    for (path, owners) in &evidence.owners {
        pre_evidence
            .owners
            .entry(path.clone())
            .or_default()
            .extend(owners.iter().cloned());
    }
    pre_evidence.observations = evidence.observations.clone();
    let change = classify_scan_change_with_plan_hashes(
        &pre_evidence,
        &evidence,
        config,
        &dest_asset_roots(config, &pdfs),
        &intake,
        true,
        &plan_outcomes,
    );
    Ok(PreparationAttempt {
        prepared: PreparedFullScan {
            config: config.clone(),
            invocation_date,
            intake,
            pdfs,
            plan_outcomes,
            // Keep the pre-plan snapshot as the last trusted baseline when
            // this pass is stale. Stable attempts adopt `evidence` above.
            evidence: pre_evidence,
            refresh_budget,
            scope,
            draft_annotation_candidates: drafts_candidates,
            draft_rendered: drafts_rendered,
        },
        observed: evidence,
        change,
    })
}

/// Output-collision validation for a scoped run: a selected PDF whose ref
/// note collides with another library PDF must fail, but unselected PDFs'
/// bytes are never opened or hashed. Listing lib/ names is fine.
pub(super) fn validate_scoped_output_collisions(
    config: &Config,
    selected: &[PathBuf],
) -> Result<()> {
    let mut full_lib = Vec::new();
    if config.lib_dir.is_dir() {
        super::doctor::collect_pdf_paths_from_dir(
            &config.lib_dir,
            &mut full_lib,
        )?;
    }
    let selected_set: BTreeSet<&PathBuf> = selected.iter().collect();
    let mut by_note: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for pdf in selected {
        let note = super::io::ref_note_path(config, pdf)?;
        by_note.entry(note).or_default().push(pdf.clone());
    }
    for pdf in full_lib {
        if selected_set.contains(&pdf) {
            continue;
        }
        let Ok(note) = super::io::ref_note_path(config, &pdf) else {
            continue;
        };
        by_note.entry(note).or_default().push(pdf);
    }
    let collisions = by_note
        .into_iter()
        .filter(|(_, pdfs)| {
            pdfs.len() > 1 && pdfs.iter().any(|pdf| selected_set.contains(pdf))
        })
        .collect::<Vec<_>>();
    if collisions.is_empty() {
        return Ok(());
    }
    let mut message =
        String::from("output path collision(s) detected before writes:");
    let mut targets = Vec::new();
    for (note_path, mut pdfs) in collisions {
        pdfs.sort();
        message.push('\n');
        message.push_str("  ");
        message.push_str(&note_path.display().to_string());
        message.push_str(" <= ");
        message.push_str(
            &pdfs
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        );
        targets.push(note_path);
    }
    Err(CommandError::new(message)
        .with_code("output_collision")
        .with_paths(targets))
}

/// Scoped preparation: plan, lock, and write only the named library PDFs.
/// Intake stays empty, xlib is never walked, and the vault-Markdown baseline
/// plus `RefTaskIndex` stay vault-wide (narrowing them belongs to the
/// full-scan follow-up).
#[allow(clippy::too_many_arguments)]
fn prepare_scoped_from_inputs_once(
    config: &Config,
    options: SyncOptions,
    jobs: usize,
    mut selected: Vec<PathBuf>,
    invocation_date: Option<String>,
    refresh_budget: ScanRefreshBudget,
    scope: ScanScope,
) -> Result<PreparationAttempt> {
    selected.sort();
    selected.dedup();
    let pdfs = selected.clone();
    let intake = Vec::new();
    validate_scoped_output_collisions(config, &pdfs)?;
    let mut pre_evidence =
        capture_pre_scan_evidence(config, &pdfs, &intake, &scope)?;
    scan_test::pause("after_snapshot");
    let ctx = match invocation_date {
        Some(invocation_date) => ScanContext::build_on(config, invocation_date),
        None => ScanContext::build(config),
    };
    pre_evidence.candidates = candidates_by_pdf(config, &pdfs, &ctx);
    pre_evidence.index_rest_fingerprint = index_rest_fingerprint(&ctx);
    let invocation_date = ctx.invocation_date.clone();
    let mut plan_outcomes =
        plan_pdfs(config, &pdfs, options.clone(), jobs, &ctx);
    let mut drafts_candidates: BTreeMap<PathBuf, Vec<AnnotationTaskCandidate>> =
        BTreeMap::new();
    let mut drafts_rendered: BTreeMap<PathBuf, (String, String, &'static str)> =
        BTreeMap::new();
    for outcome in &plan_outcomes {
        if let ScanPlanOutcome::Planned(plan) = outcome {
            drafts_candidates.insert(
                plan.pdf.clone(),
                plan.annotation_task_candidates.clone(),
            );
            drafts_rendered.insert(
                plan.pdf.clone(),
                (
                    plan.rendered_body.clone(),
                    plan.stable_rendered_note.clone(),
                    plan.stable_note_action,
                ),
            );
        }
    }
    {
        let mut plans_to_finalize = plan_outcomes
            .iter_mut()
            .filter_map(|outcome| match outcome {
                ScanPlanOutcome::Planned(plan) => Some(plan.as_mut()),
                ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => None,
            })
            .collect::<Vec<_>>();
        finalize_annotation_task_plans(config, &mut plans_to_finalize, &ctx)?;
        reserve_preview_ids(config, &mut plans_to_finalize, &ctx)?;
    }
    scan_test::pause("before_evidence");
    let mut evidence = capture_scan_evidence(
        config,
        &pdfs,
        &intake,
        &plan_outcomes,
        &ctx,
        &scope,
    )?;
    let fresh_ctx = ScanContext::build_on(config, invocation_date.clone());
    evidence.candidates = candidates_by_pdf(config, &pdfs, &fresh_ctx);
    evidence.index_rest_fingerprint = index_rest_fingerprint(&fresh_ctx);
    evidence.planned_pdfs = pdfs.clone();
    refresh_evidence_pdf_hashes(&mut evidence)?;
    complete_comparison_evidence(&pre_evidence, &mut evidence)?;
    for (path, owners) in &evidence.owners {
        pre_evidence
            .owners
            .entry(path.clone())
            .or_default()
            .extend(owners.iter().cloned());
    }
    pre_evidence.observations = evidence.observations.clone();
    let change = classify_scan_change_with_plan_hashes(
        &pre_evidence,
        &evidence,
        config,
        &dest_asset_roots(config, &pdfs),
        &intake,
        true,
        &plan_outcomes,
    );
    Ok(PreparationAttempt {
        prepared: PreparedFullScan {
            config: config.clone(),
            invocation_date,
            intake,
            pdfs,
            plan_outcomes,
            evidence: pre_evidence,
            refresh_budget,
            scope,
            draft_annotation_candidates: drafts_candidates,
            draft_rendered: drafts_rendered,
        },
        observed: evidence,
        change,
    })
}

fn refresh_evidence_pdf_hashes(evidence: &mut ScanInputEvidence) -> Result<()> {
    let pdfs = evidence.pdf_hashes.keys().cloned().collect::<Vec<_>>();
    for pdf in pdfs {
        let state = fingerprint_file(&pdf)?;
        if let Some(hash) = state.sha256 {
            evidence.pdf_hashes.insert(pdf, hash);
        } else {
            evidence.pdf_hashes.remove(&pdf);
        }
    }
    Ok(())
}

/// Keep prior dependencies in the comparison snapshot for this pass, even
/// when a replacement outcome is Held or Failed and no longer reports them.
/// Re-read the bytes so a removed or edited destination remains visible;
/// stable prepared evidence still adopts only the new outcomes.
fn complete_comparison_evidence(
    previous: &ScanInputEvidence,
    current: &mut ScanInputEvidence,
) -> Result<()> {
    for path in previous.file_states.keys() {
        current
            .file_states
            .insert(path.clone(), fingerprint_file(path)?);
    }
    for (path, owners) in &previous.owners {
        current
            .owners
            .entry(path.clone())
            .or_default()
            .extend(owners.iter().cloned());
    }
    Ok(())
}

/// Union live outcome dependencies into a pre-snapshot copy so its bytes are
/// compared with the flags/owners actually used by retained and newly
/// produced outcomes. Prior dependencies are preserved (never narrowed) so
/// removed inputs, destination edits, and Planned-to-Failed/Held transitions
/// stay visible; per-PDF granularity is kept instead of assigning every
/// Markdown file to every PDF.
fn merge_live_dependencies_into_comparison_old(
    old: &mut ScanInputEvidence,
    live: &ScanInputEvidence,
) {
    for (path, owners) in &live.owners {
        old.owners
            .entry(path.clone())
            .or_default()
            .extend(owners.iter().cloned());
    }
    for (pdf, live_obs) in &live.observations {
        old.observations
            .entry(pdf.clone())
            .and_modify(|old_obs| {
                old_obs.consulted_vault_links |= live_obs.consulted_vault_links;
                old_obs.consulted_parent_targets |=
                    live_obs.consulted_parent_targets;
                old_obs.consulted_lineage |= live_obs.consulted_lineage;
                old_obs.complete &= live_obs.complete;
            })
            .or_insert_with(|| live_obs.clone());
    }
}

fn validate_prepared_asset_collisions(
    prepared: &PreparedFullScan,
) -> Result<()> {
    let plans = prepared
        .plan_outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            ScanPlanOutcome::Planned(plan) => Some(plan.as_ref()),
            ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => None,
        })
        .collect::<Vec<_>>();
    validate_planned_asset_collisions(&plans)
}

pub(super) fn full_rebuild_prepared(
    prepared: PreparedFullScan,
    options: SyncOptions,
    jobs: usize,
    reason: &str,
) -> Result<PreparedFullScan> {
    if !prepared.refresh_budget.full_rebuild_available {
        return Err(scan_inputs_changed_error(reason));
    }
    let budget = ScanRefreshBudget {
        full_rebuild_available: false,
        ..prepared.refresh_budget
    };
    let config = prepared.config.clone();
    let scope = prepared.scope.clone();
    let invocation_date = prepared.invocation_date.clone();
    prepare_full_scan(
        &config,
        options,
        jobs,
        Some(invocation_date),
        budget,
        scope,
    )
}

/// Converge a provisional or freshly prepared scan using the invocation's
/// shared four-pass subset refresh budget and one full rebuild allowance.
pub(super) fn settle_prepared_scan(
    mut prepared: PreparedFullScan,
    mut change: ScanChange,
    options: SyncOptions,
    jobs: usize,
) -> Result<PreparedFullScan> {
    loop {
        match change {
            ScanChange::Unchanged => {
                validate_prepared_asset_collisions(&prepared)?;
                return Ok(prepared);
            }
            ScanChange::DestinationAsset { reason } => {
                return Err(destination_asset_changed_error(&reason));
            }
            ScanChange::Rebuild { reason } => {
                prepared = full_rebuild_prepared(
                    prepared,
                    options.clone(),
                    jobs,
                    &reason,
                )?;
                change = classify_prepared_scan(&prepared)?;
            }
            ScanChange::Refresh { pdfs, reason } => {
                if prepared.refresh_budget.refreshes_remaining == 0 {
                    prepared = full_rebuild_prepared(
                        prepared,
                        options.clone(),
                        jobs,
                        &reason,
                    )?;
                    change = classify_prepared_scan(&prepared)?;
                    continue;
                }
                let (updated, next_change) = refresh_prepared_once(
                    prepared,
                    &pdfs,
                    options.clone(),
                    jobs,
                )?;
                prepared = updated;
                change = next_change;
            }
        }
    }
}

/// Refresh one ordered subset outside writer locks. The last trusted
/// evidence is compared to a fresh pre-snapshot before any plan is
/// replaced, so edits arriving between detection and refresh join the same
/// pass. A stable result adopts the clean post-snapshot (live outcomes
/// only); a stale result retains the pre bytes with the union of prior and
/// live dependencies as the next trusted baseline.
pub(super) fn refresh_prepared_once(
    mut prepared: PreparedFullScan,
    pending_pdfs: &BTreeSet<PathBuf>,
    options: SyncOptions,
    jobs: usize,
) -> Result<(PreparedFullScan, ScanChange)> {
    // Let adversarial tests place a second edit after stale detection but
    // before this pass captures its fresh input baseline.
    scan_test::pause("before_refresh");
    let ctx = ScanContext::build_on(
        &prepared.config,
        prepared.invocation_date.clone(),
    );
    let mut pre = capture_scan_evidence(
        &prepared.config,
        &prepared.pdfs,
        &prepared.intake,
        &prepared.plan_outcomes,
        &ctx,
        &prepared.scope,
    )?;
    pre.planned_pdfs = if prepared.scope.is_scoped() {
        prepared.pdfs.clone()
    } else {
        planned_pdfs_from_membership(
            &prepared.config,
            options.clone(),
            &prepared.intake,
            &pre.lib_pdfs,
            &pre.xlib_members,
        )?
    };
    refresh_evidence_pdf_hashes(&mut pre)?;
    complete_comparison_evidence(&prepared.evidence, &mut pre)?;
    let dest_roots = dest_asset_roots(&prepared.config, &prepared.pdfs);
    let latest = classify_scan_change_with_plan_hashes(
        &prepared.evidence,
        &pre,
        &prepared.config,
        &dest_roots,
        &prepared.intake,
        false,
        &prepared.plan_outcomes,
    );
    match &latest {
        change @ (ScanChange::DestinationAsset { .. }
        | ScanChange::Rebuild { .. }) => {
            return Ok((prepared, (*change).clone()));
        }
        ScanChange::Unchanged | ScanChange::Refresh { .. } => {}
    }

    let mut selected = pending_pdfs.clone();
    if let ScanChange::Refresh { pdfs, .. } = &latest {
        selected.extend(pdfs.iter().cloned());
    }
    prepared.refresh_budget.refreshes_remaining -= 1;
    let selected = prepared
        .pdfs
        .iter()
        .filter(|pdf| selected.contains(*pdf))
        .cloned()
        .collect::<Vec<_>>();

    // This pre-snapshot is the baseline for plans retained from the
    // previous pass and every replacement produced below.
    prepared.evidence = pre.clone();
    reset_prepared_finalization(&mut prepared);
    let selected_set = selected.iter().cloned().collect::<BTreeSet<_>>();
    prepared
        .draft_annotation_candidates
        .retain(|pdf, _| !selected_set.contains(pdf));
    prepared
        .draft_rendered
        .retain(|pdf, _| !selected_set.contains(pdf));
    prepared
        .plan_outcomes
        .retain(|outcome| !selected_set.contains(plan_outcome_pdf(outcome)));

    let replacements = if selected.is_empty() {
        Vec::new()
    } else {
        plan_pdfs(&prepared.config, &selected, options.clone(), jobs, &ctx)
    };
    for outcome in &replacements {
        if let ScanPlanOutcome::Planned(plan) = outcome {
            prepared.draft_annotation_candidates.insert(
                plan.pdf.clone(),
                plan.annotation_task_candidates.clone(),
            );
            prepared.draft_rendered.insert(
                plan.pdf.clone(),
                (
                    plan.rendered_body.clone(),
                    plan.stable_rendered_note.clone(),
                    plan.stable_note_action,
                ),
            );
        }
    }
    prepared.plan_outcomes.extend(replacements);
    prepared.plan_outcomes.sort_by_key(|outcome| {
        prepared
            .pdfs
            .iter()
            .position(|pdf| pdf == plan_outcome_pdf(outcome))
            .unwrap_or(usize::MAX)
    });
    {
        let mut plans_to_finalize = prepared
            .plan_outcomes
            .iter_mut()
            .filter_map(|outcome| match outcome {
                ScanPlanOutcome::Planned(plan) => Some(plan.as_mut()),
                ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => None,
            })
            .collect::<Vec<_>>();
        finalize_annotation_task_plans(
            &prepared.config,
            &mut plans_to_finalize,
            &ctx,
        )?;
        reserve_preview_ids(&prepared.config, &mut plans_to_finalize, &ctx)?;
    }

    scan_test::pause("before_refresh_evidence");
    // Read the shared index again after finalization. If it changed while
    // drafts were being refreshed, the next pass will re-finalize against
    // the current index without accepting stale reservations.
    let post_ctx = ScanContext::build_on(
        &prepared.config,
        prepared.invocation_date.clone(),
    );
    let mut post = capture_scan_evidence(
        &prepared.config,
        &prepared.pdfs,
        &prepared.intake,
        &prepared.plan_outcomes,
        &post_ctx,
        &prepared.scope,
    )?;
    post.planned_pdfs = if prepared.scope.is_scoped() {
        prepared.pdfs.clone()
    } else {
        planned_pdfs_from_membership(
            &prepared.config,
            options.clone(),
            &prepared.intake,
            &post.lib_pdfs,
            &post.xlib_members,
        )?
    };
    refresh_evidence_pdf_hashes(&mut post)?;
    // Live outcome evidence (retained plus newly produced) drives the
    // pre/post comparison; comparison-only owners must not leak into the
    // stored baseline. Keep a clean copy for stable adoption, then compare
    // the pre bytes against the live dependencies.
    let clean_post = post.clone();
    let mut comparison_old = pre.clone();
    merge_live_dependencies_into_comparison_old(
        &mut comparison_old,
        &clean_post,
    );
    let mut comparison_new = clean_post.clone();
    complete_comparison_evidence(&comparison_old, &mut comparison_new)?;
    let change = classify_scan_change_with_plan_hashes(
        &comparison_old,
        &comparison_new,
        &prepared.config,
        &dest_roots,
        &prepared.intake,
        false,
        &prepared.plan_outcomes,
    );
    if change == ScanChange::Unchanged {
        prepared.evidence = clean_post;
    } else {
        // Retain the pre bytes with the union of prior and live dependencies
        // so the next pass classifies the new drafts correctly.
        prepared.evidence = comparison_old;
    }
    Ok((prepared, change))
}

/// Convenience read-only preparation: discover intake, then snapshot
/// membership and plan from that same enumeration. Dry runs include xlib
/// PDFs. Write mode lists the existing library only (empty when `lib/` is
/// missing and intake is pending, so an xlib-only vault can still prepare
/// outside the locks).
pub(super) fn prepare_full_scan(
    config: &Config,
    options: SyncOptions,
    jobs: usize,
    invocation_date: Option<String>,
    refresh_budget: ScanRefreshBudget,
    scope: ScanScope,
) -> Result<PreparedFullScan> {
    // Scoped runs never drain xlib/ and never record intake health.
    if scope.is_scoped() {
        return prepare_from_inputs(
            config,
            options,
            jobs,
            Vec::new(),
            invocation_date,
            refresh_budget,
            scope,
        );
    }
    let intake = plan_xlib_intake(config)?;
    prepare_from_inputs(
        config,
        options,
        jobs,
        intake,
        invocation_date,
        refresh_budget,
        scope,
    )
}

/// Bounded unlocked preparation convergence. Ordinary changes refresh only
/// the affected PDFs (or just shared finalization); global changes and an
/// exhausted subset budget use the one full rebuild allowance. Destination
/// asset changes fail closed because overwrite protection cannot safely
/// adopt those bytes as a new baseline. Sustained churn returns
/// `inputs_changed` with a rerun hint, and no refresh runs under writer locks.
pub(super) fn prepare_full_scan_with_retry(
    config: &Config,
    options: SyncOptions,
    jobs: usize,
    scope: ScanScope,
) -> Result<PreparedFullScan> {
    prepare_full_scan_with_retry_date(config, options, jobs, None, scope)
}

#[cfg(test)]
fn is_inputs_changed_during_planning(error: &CommandError) -> bool {
    error.code == Some("inputs_changed")
        && error
            .message
            .contains("scan inputs changed during planning")
        && !error.message.contains("destination asset changed")
}

pub(super) fn prepare_full_scan_with_retry_date(
    config: &Config,
    options: SyncOptions,
    jobs: usize,
    invocation_date: Option<String>,
    scope: ScanScope,
) -> Result<PreparedFullScan> {
    // Resolve the clock once. Every subset refresh and rebuild reuses this
    // value. The budget is attached to the prepared scan for continuation
    // during lock revalidation; intake execution itself never retries.
    let invocation_date = pin_invocation_date(invocation_date);
    let prepared = prepare_full_scan(
        config,
        options.clone(),
        jobs,
        Some(invocation_date),
        ScanRefreshBudget::default(),
        scope,
    )?;
    let change = classify_prepared_scan(&prepared)?;
    settle_prepared_scan(prepared, change, options, jobs)
}

fn plan_outcome_pdf(outcome: &ScanPlanOutcome) -> &Path {
    match outcome {
        ScanPlanOutcome::Planned(plan) => plan.pdf.as_path(),
        ScanPlanOutcome::Held(hold) => hold.pdf.as_path(),
        ScanPlanOutcome::Failed(failure) => failure.pdf.as_path(),
    }
}

/// PDFs that intake moved into the library, plus existing library PDFs
/// that received late audio and must be replanned.
pub(super) fn intake_affected_pdfs(intake: &[IntakeMove]) -> Vec<PathBuf> {
    let mut pdfs = Vec::new();
    for item in intake {
        if is_pdf_path(&item.destination) {
            pdfs.push(item.destination.clone());
        } else {
            let pdf = item.destination.with_extension("pdf");
            if pdf.is_file() {
                pdfs.push(pdf);
            }
        }
    }
    pdfs.sort();
    pdfs.dedup();
    pdfs
}

/// Move and plan only newly intaken / late-audio-affected PDFs, then
/// rebuild shared ID reservations over the combined ordered set. Existing
/// library plans are reused. Must run after intake moves, while the
/// mutation locks are still held; never retries.
pub(super) fn integrate_intake_plans(
    prepared: &mut PreparedFullScan,
    intake: &[IntakeMove],
    options: SyncOptions,
    jobs: usize,
) -> Result<()> {
    let new_pdfs = intake_affected_pdfs(intake);
    if new_pdfs.is_empty() {
        return Ok(());
    }
    reset_prepared_finalization(prepared);
    let ctx = ScanContext::build_on(
        &prepared.config,
        prepared.invocation_date.clone(),
    );
    let new_outcomes =
        plan_pdfs(&prepared.config, &new_pdfs, options, jobs, &ctx);
    for outcome in &new_outcomes {
        if let ScanPlanOutcome::Planned(plan) = outcome {
            prepared.draft_annotation_candidates.insert(
                plan.pdf.clone(),
                plan.annotation_task_candidates.clone(),
            );
            prepared.draft_rendered.insert(
                plan.pdf.clone(),
                (
                    plan.rendered_body.clone(),
                    plan.stable_rendered_note.clone(),
                    plan.stable_note_action,
                ),
            );
        }
    }
    let replan = new_pdfs.iter().cloned().collect::<BTreeSet<_>>();
    prepared
        .plan_outcomes
        .retain(|outcome| !replan.contains(plan_outcome_pdf(outcome)));
    prepared.plan_outcomes.extend(new_outcomes);
    let pdfs = if prepared.config.lib_dir.is_dir() {
        collect_pdf_paths(&prepared.config, false)?
    } else {
        Vec::new()
    };
    prepared.plan_outcomes.sort_by_key(|outcome| {
        pdfs.iter()
            .position(|pdf| pdf == plan_outcome_pdf(outcome))
            .unwrap_or(usize::MAX)
    });
    prepared.pdfs = pdfs;
    {
        let mut plans_to_finalize = prepared
            .plan_outcomes
            .iter_mut()
            .filter_map(|outcome| match outcome {
                ScanPlanOutcome::Planned(plan) => Some(plan.as_mut()),
                ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => None,
            })
            .collect::<Vec<_>>();
        finalize_annotation_task_plans(
            &prepared.config,
            &mut plans_to_finalize,
            &ctx,
        )?;
        reserve_preview_ids(&prepared.config, &mut plans_to_finalize, &ctx)?;
    }
    // Combined collision guards: intake planning alone cannot see conflicts
    // across the combined intake/library set. Validate prospective note
    // outputs and planned assets over the combined final plans before any
    // execution, using the existing guard helpers.
    validate_output_collisions(&prepared.config, &prepared.pdfs)?;
    {
        let combined_plans = prepared
            .plan_outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                ScanPlanOutcome::Planned(plan) => Some(plan.as_ref()),
                ScanPlanOutcome::Held(_) | ScanPlanOutcome::Failed(_) => None,
            })
            .collect::<Vec<_>>();
        validate_planned_asset_collisions(&combined_plans)?;
    }
    Ok(())
}

fn audio_companion_candidates(pdf: &Path) -> Vec<PathBuf> {
    AUDIO_COMPANION_EXTENSIONS
        .iter()
        .map(|extension| {
            let mut path = pdf.to_path_buf();
            path.set_extension(extension.trim_start_matches('.'));
            path
        })
        .collect()
}

fn capture_shared_inventory(
    config: &Config,
    pdfs: &[PathBuf],
    intake: &[IntakeMove],
    file_states: &mut BTreeMap<PathBuf, EvidenceFileState>,
    owners: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    scope: &ScanScope,
) -> Result<(
    Vec<PathBuf>,
    Vec<PathBuf>,
    Vec<PathBuf>,
    BTreeSet<PathBuf>,
    BTreeSet<PathBuf>,
)> {
    snapshot_pdf_companion_states(config, pdfs, file_states, owners)?;
    track_file(file_states, super::bob_config::config_path())?;
    // Scoped membership is the selected paths from the outset. Walking
    // lib/ or xlib/ and then erasing the result still fails on unreadable
    // xlib trees and still inventories intake the contract skips. Collect
    // membership before vault Markdown so a full scan reports the xlib
    // walk itself when that tree is unreadable.
    let (lib_pdfs, xlib_members) = match scope {
        ScanScope::Pdfs(selected) => {
            let mut lib_pdfs = selected.to_vec();
            lib_pdfs.sort();
            (lib_pdfs, Vec::new())
        }
        ScanScope::Library => {
            let mut lib_pdfs = collect_lib_membership(config)?;
            lib_pdfs.sort();
            let mut xlib_members = collect_xlib_membership(config)?;
            xlib_members.sort();
            (lib_pdfs, xlib_members)
        }
    };
    let vault_md = snapshot_vault_md_states(config, scope)?;
    let markdown_paths = vault_md.keys().cloned().collect::<BTreeSet<_>>();
    for (path, state) in vault_md {
        file_states.entry(path).or_insert(state);
    }
    let source_store = snapshot_source_store_states(config)?;
    let source_store_paths =
        source_store.keys().cloned().collect::<BTreeSet<_>>();
    for (path, state) in source_store {
        file_states.entry(path).or_insert(state);
    }
    let mut intake_destinations = intake
        .iter()
        .flat_map(|item| {
            let mut paths = vec![item.destination.clone()];
            paths.extend(item.companions.iter().map(|(_, dest)| dest.clone()));
            paths
        })
        .collect::<Vec<_>>();
    intake_destinations.sort();
    snapshot_intake_states(intake, file_states)?;
    Ok((
        lib_pdfs,
        xlib_members,
        intake_destinations,
        markdown_paths,
        source_store_paths,
    ))
}

fn capture_pre_scan_evidence(
    config: &Config,
    pdfs: &[PathBuf],
    intake: &[IntakeMove],
    scope: &ScanScope,
) -> Result<ScanInputEvidence> {
    let mut file_states = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut pdf_hashes = BTreeMap::new();
    for pdf in pdfs {
        if let Ok(hash) = super::io::sha256_file(pdf) {
            pdf_hashes.insert(pdf.clone(), hash);
        }
    }
    let (
        lib_pdfs,
        xlib_members,
        intake_destinations,
        markdown_paths,
        source_store_paths,
    ) = capture_shared_inventory(
        config,
        pdfs,
        intake,
        &mut file_states,
        &mut owners,
        scope,
    )?;
    Ok(ScanInputEvidence {
        pdf_hashes,
        file_states,
        lib_pdfs,
        xlib_members,
        intake_destinations,
        owners,
        markdown_paths,
        source_store_paths,
        candidates: BTreeMap::new(),
        observations: BTreeMap::new(),
        index_rest_fingerprint: String::new(),
        planned_pdfs: pdfs.to_vec(),
    })
}

/// Capture validation evidence together with the bytes/index used for
/// planning. Explicit trees (all vault-absolute):
/// `lib_dir` PDFs, `xlib_dir` members plus companions, each plan's
/// sidecar/companions, ref-note preimages, routed/reading target-note
/// preimages, the highlights config file, archive records consulted by
/// `replaced_capture_hold`, the source store, and prospective
/// intake-destination absence.
fn capture_scan_evidence(
    config: &Config,
    pdfs: &[PathBuf],
    intake: &[IntakeMove],
    plan_outcomes: &[ScanPlanOutcome],
    ctx: &ScanContext,
    scope: &ScanScope,
) -> Result<ScanInputEvidence> {
    let mut pdf_hashes: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut file_states: BTreeMap<PathBuf, EvidenceFileState> = BTreeMap::new();
    let mut owners: BTreeMap<PathBuf, BTreeSet<PathBuf>> = BTreeMap::new();
    let mut observations: BTreeMap<PathBuf, PlanDependencyObservations> =
        BTreeMap::new();

    for outcome in plan_outcomes {
        if let ScanPlanOutcome::Planned(plan) = outcome {
            pdf_hashes.insert(
                plan.pdf.clone(),
                plan.marker.source_pdf_sha256.clone(),
            );
        }
    }
    for pdf in pdfs {
        if !pdf_hashes.contains_key(pdf) {
            // Held/failed PDFs have no planner hash; fingerprint the bytes
            // directly so membership/content changes still invalidate.
            if let Ok(hash) = super::io::sha256_file(pdf) {
                pdf_hashes.insert(pdf.clone(), hash);
            }
        }
    }
    let (
        lib_pdfs,
        xlib_members,
        intake_destinations,
        markdown_paths,
        source_store_paths,
    ) = capture_shared_inventory(
        config,
        pdfs,
        intake,
        &mut file_states,
        &mut owners,
        scope,
    )?;
    for outcome in plan_outcomes {
        match outcome {
            ScanPlanOutcome::Planned(plan) => {
                observations
                    .insert(plan.pdf.clone(), plan.observations.clone());
                track_owned(
                    &mut file_states,
                    &mut owners,
                    plan.note_path.clone(),
                    &plan.pdf,
                )?;
                if let Some(sidecar) = plan.sidecar_path.as_ref() {
                    track_owned(
                        &mut file_states,
                        &mut owners,
                        sidecar.clone(),
                        &plan.pdf,
                    )?;
                }
                for asset in &plan.image_assets {
                    track_owned(
                        &mut file_states,
                        &mut owners,
                        asset.dest_path.clone(),
                        &plan.pdf,
                    )?;
                    track_owned(
                        &mut file_states,
                        &mut owners,
                        asset.source_path.clone(),
                        &plan.pdf,
                    )?;
                }
                for write in &plan.routed_task_note_writes {
                    track_owned(
                        &mut file_states,
                        &mut owners,
                        write.path.clone(),
                        &plan.pdf,
                    )?;
                }
                for intent in &plan.routed_intents {
                    track_owned(
                        &mut file_states,
                        &mut owners,
                        intent.path.clone(),
                        &plan.pdf,
                    )?;
                }
                if let Some(reading) = plan.reading_task_plan.as_ref() {
                    match &reading.action {
                        ReadingTaskAction::Insert {
                            destination_route, ..
                        } => {
                            track_owned(
                                &mut file_states,
                                &mut owners,
                                config
                                    .bob_dir
                                    .join(format!("{destination_route}.md")),
                                &plan.pdf,
                            )?;
                        }
                        ReadingTaskAction::BookBirth {
                            project_route,
                            parent_route,
                        } => {
                            track_owned(
                                &mut file_states,
                                &mut owners,
                                config
                                    .bob_dir
                                    .join(format!("{project_route}.md")),
                                &plan.pdf,
                            )?;
                            track_owned(
                                &mut file_states,
                                &mut owners,
                                config
                                    .bob_dir
                                    .join(format!("{parent_route}.md")),
                                &plan.pdf,
                            )?;
                            if let Some(pointer) =
                                plan.book_birth.as_ref().and_then(|birth| {
                                    birth.chapters_pointer.as_ref()
                                })
                            {
                                track_owned(
                                    &mut file_states,
                                    &mut owners,
                                    config.bob_dir.join(pointer),
                                    &plan.pdf,
                                )?;
                            }
                        }
                        ReadingTaskAction::LineEdit { .. } => {
                            if let Some(located) = plan.reading_located.as_ref()
                            {
                                track_owned(
                                    &mut file_states,
                                    &mut owners,
                                    config.bob_dir.join(&located.path),
                                    &plan.pdf,
                                )?;
                            }
                        }
                        ReadingTaskAction::NoWrite => {}
                    }
                }
                track_archive_for_note(
                    config,
                    &mut file_states,
                    &mut owners,
                    &plan.note_path,
                    Some(&plan.pdf),
                )?;
            }
            ScanPlanOutcome::Held(hold) => {
                observations.insert(
                    hold.pdf.clone(),
                    PlanDependencyObservations::default(),
                );
                track_owned(
                    &mut file_states,
                    &mut owners,
                    hold.note_path.clone(),
                    &hold.pdf,
                )?;
                track_archive_for_note(
                    config,
                    &mut file_states,
                    &mut owners,
                    &hold.note_path,
                    Some(&hold.pdf),
                )?;
            }
            ScanPlanOutcome::Failed(failure) => {
                observations
                    .insert(failure.pdf.clone(), failure.observations.clone());
                if let Ok(note_path) =
                    super::io::ref_note_path(config, &failure.pdf)
                {
                    track_owned(
                        &mut file_states,
                        &mut owners,
                        note_path.clone(),
                        &failure.pdf,
                    )?;
                    track_archive_for_note(
                        config,
                        &mut file_states,
                        &mut owners,
                        &note_path,
                        Some(&failure.pdf),
                    )?;
                }
            }
        }
    }
    Ok(ScanInputEvidence {
        pdf_hashes,
        file_states,
        lib_pdfs,
        xlib_members,
        intake_destinations,
        owners,
        markdown_paths,
        source_store_paths,
        candidates: candidates_by_pdf(config, pdfs, ctx),
        observations,
        index_rest_fingerprint: index_rest_fingerprint(ctx),
        planned_pdfs: pdfs.to_vec(),
    })
}

fn collect_lib_membership(config: &Config) -> Result<Vec<PathBuf>> {
    if !config.lib_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    super::doctor::collect_pdf_paths_from_dir(&config.lib_dir, &mut paths)?;
    // Late-audio membership also invalidates: an `.mp3` arriving beside a
    // planned PDF changes the plan. Propagate read errors instead of
    // treating unreadable membership as empty/unchanged.
    collect_audio_under(&config.lib_dir, &mut paths)?;
    Ok(paths)
}

fn collect_xlib_membership(config: &Config) -> Result<Vec<PathBuf>> {
    #[cfg(test)]
    XLIB_MEMBERSHIP_WALKS.with(|walks| walks.set(walks.get() + 1));
    if !config.xlib_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    super::doctor::collect_pdf_paths_from_dir(&config.xlib_dir, &mut out)?;
    collect_audio_under(&config.xlib_dir, &mut out)?;
    Ok(out)
}

/// Conservative content-and-membership snapshot of the relevant Markdown
/// trees: the union of `vault_note_paths` and the `vault_links` walker.
/// Errors propagate so unreadable inputs fail closed instead of reading
/// as empty/unchanged.
fn snapshot_vault_md_states(
    config: &Config,
    scope: &ScanScope,
) -> Result<BTreeMap<PathBuf, EvidenceFileState>> {
    let relative_paths = collect_coherence_markdown_paths(config, scope)?;
    let mut states = BTreeMap::new();
    for relative in relative_paths {
        let absolute = config.bob_dir.join(&relative);
        let state = fingerprint_file(&absolute)?;
        states.insert(absolute, state);
    }
    Ok(states)
}

/// Snapshot present/absent sidecars, both TextBundle text filenames,
/// nested source assets, dest asset trees, image-note source files named
/// in those sidecars, audio companions, prospective notes, and archive
/// metadata for each planned PDF. Conservative: inputs the planner may
/// later name are hashed here so a post-planning capture cannot attach
/// newer bytes to an older plan. Each companion is owned by that PDF.
fn snapshot_pdf_companion_states(
    config: &Config,
    pdfs: &[PathBuf],
    file_states: &mut BTreeMap<PathBuf, EvidenceFileState>,
    owners: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
) -> Result<()> {
    let home = bob_env::home_dir();
    for pdf in pdfs {
        track_owned(file_states, owners, pdf.clone(), pdf)?;
        let mut sidecar = pdf.clone();
        sidecar.set_extension("md");
        track_owned(file_states, owners, sidecar, pdf)?;
        let mut textbundle = pdf.clone();
        textbundle.set_extension("textbundle");
        track_tree_contents(file_states, &textbundle, "TextBundle")?;
        assign_tree_owner(owners, file_states, &textbundle, pdf);
        snapshot_image_note_sources(pdf, &home, file_states, owners)?;
        for companion in audio_companion_candidates(pdf) {
            track_owned(file_states, owners, companion, pdf)?;
        }
        if let Ok(note_path) = super::io::ref_note_path(config, pdf) {
            track_owned(file_states, owners, note_path.clone(), pdf)?;
            if let Ok(assets_dir) = ref_note_assets_dir(&note_path) {
                track_tree_contents(file_states, &assets_dir, "asset tree")?;
                assign_tree_owner(owners, file_states, &assets_dir, pdf);
            }
            track_archive_for_note(
                config,
                file_states,
                owners,
                &note_path,
                Some(pdf),
            )?;
        }
    }
    Ok(())
}

fn assign_tree_owner(
    owners: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    file_states: &BTreeMap<PathBuf, EvidenceFileState>,
    root: &Path,
    pdf: &Path,
) {
    for path in file_states.keys() {
        if path == root || path.starts_with(root) {
            add_owner(owners, path, pdf);
        }
    }
}

/// Fingerprint image-note source files the sidecar already names, including
/// a present or absent `~/tmp/screenshots/...` path. Planning later tracks
/// those same paths on `plan.image_assets`; without this, a file that
/// existed before planning looks like `input added` in the post evidence.
fn snapshot_image_note_sources(
    pdf: &Path,
    home: &Path,
    file_states: &mut BTreeMap<PathBuf, EvidenceFileState>,
    owners: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
) -> Result<()> {
    let mut candidates = vec![pdf.with_extension("md")];
    let bundle = pdf.with_extension("textbundle");
    for name in super::TEXTBUNDLE_TEXT_FILES {
        candidates.push(bundle.join(name));
    }
    for path in candidates {
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                continue;
            }
            Err(error) => {
                return Err(CommandError::new(format!(
                    "read image-note sidecar {}: {error}",
                    path.display()
                )));
            }
        };
        for line in text.lines() {
            for image_note in parse_image_note_refs(line) {
                let source =
                    expand_image_note_source(&image_note.source_text, home);
                track_owned(file_states, owners, source, pdf)?;
            }
        }
    }
    Ok(())
}

fn snapshot_intake_states(
    intake: &[IntakeMove],
    file_states: &mut BTreeMap<PathBuf, EvidenceFileState>,
) -> Result<()> {
    for item in intake {
        track_file(file_states, item.source.clone())?;
        track_file(file_states, item.destination.clone())?;
        for (source, dest) in &item.companions {
            track_file(file_states, source.clone())?;
            track_file(file_states, dest.clone())?;
        }
    }
    Ok(())
}

/// Track a directory tree's nested files with content hashes, not just
/// directory existence. `text.md`/`text.markdown` plus source or dest
/// assets the planner reads must invalidate on a same-length edit.
/// Enumeration errors fail closed instead of reading as unchanged.
fn track_tree_contents(
    file_states: &mut BTreeMap<PathBuf, EvidenceFileState>,
    root: &Path,
    what: &str,
) -> Result<()> {
    let state = fingerprint_file(root)?;
    file_states.entry(root.to_path_buf()).or_insert(state);
    if !root.is_dir() {
        return Ok(());
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir).map_err(|error| {
            CommandError::new(format!("scan {what} {}: {error}", dir.display()))
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                CommandError::new(format!(
                    "scan {what} {}: {error}",
                    dir.display()
                ))
            })?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|error| {
                CommandError::new(format!(
                    "stat {what} input {}: {error}",
                    path.display()
                ))
            })?;
            if kind.is_dir() {
                if path
                    .file_name()
                    .is_some_and(|name| name == ".git" || name == ".bob")
                {
                    continue;
                }
                stack.push(path);
            } else if kind.is_file() && !file_states.contains_key(&path) {
                let state = fingerprint_file(&path)?;
                file_states.insert(path, state);
            }
        }
    }
    Ok(())
}

/// Track archive/capture metadata consulted by `replaced_capture_hold` for
/// one live note: the archive note, its annotated PDF, and its assets path.
/// Shared for Planned, Held, and Failed outcomes so holds and failures do
/// not rely only on the plan's selected output paths.
fn track_archive_for_note(
    config: &Config,
    file_states: &mut BTreeMap<PathBuf, EvidenceFileState>,
    owners: &mut BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    note_path: &Path,
    pdf: Option<&Path>,
) -> Result<()> {
    let note_rel = note_path
        .strip_prefix(&config.bob_dir)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    if note_rel.is_empty() {
        return Ok(());
    }
    let Ok(records) = super::overwrite::archive::records_for_live_note(
        &config.bob_dir,
        &note_rel,
    ) else {
        return Ok(());
    };
    for record in records {
        let note_abs = config.bob_dir.join(&record.note_path);
        if !file_states.contains_key(&note_abs) {
            file_states.insert(note_abs.clone(), fingerprint_file(&note_abs)?);
        }
        if let Some(owner) = pdf {
            add_owner(owners, &note_abs, owner);
        }
        if let Some(annotated) = record.annotated_pdf.as_ref() {
            let pdf_abs = config.bob_dir.join(&annotated.path);
            if !file_states.contains_key(&pdf_abs) {
                file_states
                    .insert(pdf_abs.clone(), fingerprint_file(&pdf_abs)?);
            }
            if let Some(owner) = pdf {
                add_owner(owners, &pdf_abs, owner);
            }
        }
        if let Some(assets) = record.assets_path.as_ref() {
            let assets_abs = config.bob_dir.join(assets);
            file_states.entry(assets_abs.clone()).or_insert_with(|| {
                EvidenceFileState {
                    exists: assets_abs.exists(),
                    sha256: None,
                }
            });
            if let Some(owner) = pdf {
                add_owner(owners, &assets_abs, owner);
            }
        }
    }
    Ok(())
}

fn collect_audio_under(directory: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries = fs::read_dir(directory).map_err(|error| {
        CommandError::new(format!(
            "scan audio membership {}: {error}",
            directory.display()
        ))
    })?;
    let mut entries = entries
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| {
            CommandError::new(format!(
                "scan audio membership {}: {error}",
                directory.display()
            ))
        })?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type().map_err(|error| {
            CommandError::new(format!(
                "stat audio membership {}: {error}",
                path.display()
            ))
        })?;
        if kind.is_dir() {
            if path
                .file_name()
                .is_some_and(|name| name == ".git" || name == ".bob")
            {
                continue;
            }
            collect_audio_under(&path, out)?;
        } else if kind.is_file()
            && path.extension().and_then(|ext| ext.to_str()).is_some_and(
                |ext| {
                    AUDIO_COMPANION_EXTENSIONS.iter().any(|candidate| {
                        candidate
                            .trim_start_matches('.')
                            .eq_ignore_ascii_case(ext)
                    })
                },
            )
        {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
