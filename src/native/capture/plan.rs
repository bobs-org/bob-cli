//! Batch/item planning and capture formatting helpers.
use super::agent_waits::DraftedTask;
use super::keep_moving_net::KeepMovingTrace;
use super::label_facts::{
    check_label_descriptions, describe_relation_updates, LabelFacts,
    OneOffForm, TypedLabel,
};
use super::machine::Held;
use super::todo_rows::FoundBy;
use super::*;
use crate::native::block_ids_in_use::BlockIdsInUse;
use crate::native::capture_language::draft_refs::{
    DraftOccurrence, DraftRefKind,
};
use crate::native::parent_notes::{self, ParentCandidate};
use crate::native::questions::draft::question_policy_for_draft;
use crate::native::task_instants::stamp_birth;
use crate::native::task_log_stamp::task_log_stamp;
use crate::native::task_settle::SettleContext;
use crate::native::task_todos::confirm::{mentions_agent, mentions_todo};
use chrono::NaiveDateTime;
use std::cell::OnceCell;
use std::collections::HashSet;

pub(super) fn clip_plan_error(
    error: capture_clip::ClipPlanError,
) -> CaptureError {
    let message = error.to_string();
    match error.capture_code() {
        Some(code) => CaptureError::io_code(message, code),
        None => CaptureError::io(message),
    }
}

fn settle_latest_idless_offer_ordinals(
    items: &mut [PlannedCaptureItem],
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    tasks_settings: &crate::native::task_status_hooks::TasksSettings,
) {
    let Some(item) = items.last_mut() else {
        return;
    };
    super::task_complete::settle_idless_offer_ordinals(
        std::slice::from_mut(item),
        planner,
        bob_dir,
        tasks_settings,
    );
}

pub(super) fn append_clip_plan_warnings(
    plan: &capture_clip::ClipPlan,
    warnings: &mut Vec<CaptureWarning>,
) {
    append_clip_plans_warnings(std::slice::from_ref(plan), warnings);
}

pub(super) fn append_clip_plans_warnings(
    plans: &[capture_clip::ClipPlan],
    warnings: &mut Vec<CaptureWarning>,
) {
    for plan in plans {
        warnings.extend(plan.warnings.iter().map(|warning| {
            CaptureWarning::Structured(StructuredCaptureWarning {
                code: warning.code,
                label: None,
                count: None,
                message: warning.message.clone(),
            })
        }));
    }
}

/// Ordered effective clip requests for one item, in draft order: the
/// parent line (or a `--clip` injection when no line has an explicit site),
/// then every line-owned child site. The batch snapshot sizes its single
/// history read from these.
pub(super) fn effective_clip_requests(
    parsed: &ParsedCaptureText,
    request: &CaptureRequest,
) -> Vec<ClipRequest> {
    effective_clip_sites(parsed, request.forced_clip.as_ref())
        .into_iter()
        .map(|site| site.request)
        .collect()
}

pub(super) struct PlannedCaptureBatch {
    /// The agents that cannot start yet, when this plan took others for them
    /// and has to be made again.
    pub(super) held_instead: Option<Held>,
    /// SHA-256 of the ordered JSON string array of clipboard values selected
    /// by all clip sites. Absent when no clipboard values were selected.
    pub(super) clip_sha256: Option<String>,
    pub(super) items: Vec<PlannedCaptureItem>,
    pub(super) text_files: Vec<StagedTextFile>,
    pub(super) read_guards: super::batch::BatchReadGuards,
    pub(super) questions: DraftQuestions,
    pub(super) global_destination: Option<GlobalDestinationSummary>,
    pub(super) offer_closes: Vec<OfferCloseJson>,
    pub(super) warnings: Vec<CaptureWarning>,
    pub(super) plan_budget: Option<CapturePlanBudget>,
    pub(super) pomodoro_blocks: Vec<PomodoroBlockJson>,
    pub(super) task_blocks: Vec<TaskBlockJson>,
    pub(super) section_blocks: Vec<SectionBlockJson>,
    pub(super) inbox_route: InboxRouteReport,
    pub(super) move_choice: super::move_choice::MoveChoiceReport,
    pub(super) type_agreement: Vec<TypeAgreementJson>,
    /// Routed tasks' source→destination landings, in move order. The
    /// block trackers and `open_notes` forward entries through these.
    pub(super) routed_landings: Vec<RoutedTaskMove>,
    pub(super) template: Option<capture_language::template::TemplateSummary>,
    pub(super) template_rows: Vec<Option<capture_language::TemplateRowSummary>>,
    /// Ref jobs staged by reference items, in batch order. The commit
    /// enqueues them as rolled-back side effects and patches each
    /// item's `ref.job` with the created id.
    pub(super) staged_jobs: Vec<StagedRefJob>,
    /// Per-vault read accounting for the relation/dependency byte pass.
    /// This is present only in library tests so call-site gates can prove
    /// that ordinary captures and no-op closes add no snapshot I/O.
    #[cfg(test)]
    pub(super) catalog_walks: usize,
    #[cfg(test)]
    pub(super) snapshot_read_counts: BTreeMap<PathBuf, usize>,
    /// Vault `DependencyGraph` builds this batch performed. Backward
    /// draft-edge batches build none.
    #[cfg(test)]
    pub(super) graph_builds: usize,
    /// How often those builds scanned each note.
    #[cfg(test)]
    pub(super) graph_scan_counts: BTreeMap<PathBuf, usize>,
    /// The final notes whose TODOs were read to mark the preview, one entry
    /// per read.
    #[cfg(test)]
    pub(super) todo_reads: Vec<PathBuf>,
    /// Accounting for preview mark reads and scans in tests.
    #[cfg(test)]
    pub(super) mark_stats: PreviewMarksStats,
    /// The notes the planner read from disk, one entry per read.
    #[cfg(test)]
    pub(super) note_opens: Vec<PathBuf>,
    /// Record-catalog folders loaded while planning this batch, plus the
    /// files opened for them. Library tests use these to prove that
    /// ordinary drafts never touch the record-index path, album drafts
    /// read only their album slice, and multi-item drafts scan once.
    #[cfg(test)]
    pub(super) record_folders: Vec<String>,
    #[cfg(test)]
    pub(super) record_files_opened: usize,
    /// Staged album records-index edits, in path order. Dry-run and commit
    /// share these bytes through the result's `album_files`.
    pub(super) album_files: Vec<AlbumFileJson>,
    /// Pre-existing album neighbours whose walk lines changed in this batch.
    pub(super) walk_files: Vec<super::output::WalkFileJson>,
    /// Frozen pre-close requirement owners collected after the successor
    /// net, in closing order across the batch.
    pub(super) req_owners:
        Vec<crate::native::task_complete::req_close::ReqCloseOwner>,
    /// Structural carry/drop plan applied by the req post-pass. Empty
    /// when the batch wrote no requirement bytes.
    pub(super) req_write_plan:
        crate::native::task_complete::req_writes::ReqWritePlan,
    /// Navigation pin resolved against the requirement-first card.
    /// Task-offer pins stay on `CaptureRequest::jump_offer`.
    pub(super) req_jump:
        Option<crate::native::task_complete::req_verdicts::ReqCardTarget>,
    /// True when this plan used the requirement-first number space.
    pub(super) req_aware: bool,
    /// Applied requirement receipts, filled after the final plan.
    pub(super) req_outcomes: Vec<super::req_choice::ReqOutcomeJson>,
    pub(super) close_after: Option<super::close_after::Notice>,
    /// Guarded Gmail Task closes in the final plan. Absent when nothing
    /// is guarded.
    pub(super) mail_close: Option<MailCloseReport>,
    /// Where the tasks of `text_files` came from.
    pub(super) task_lineage: TaskLineage,
    /// What the tasks this batch newly tags `#agent` still need.
    pub(super) agent_needs: super::agent_needs::AgentNeeds,
    /// Today's links for the tasks this batch newly tags `#agent`.
    pub(super) agent_links: super::agent_links::AgentLinks,
    /// The agent that signed at least one record-note bullet in this
    /// batch. `None` when no signer resolved or nothing was signed.
    pub(super) agent: Option<crate::native::agent_signature::AgentSignature>,
}

/// One reference item's staged ref job plus its position in the
/// batch's `items`, so the commit can patch the created job id back.
pub(super) struct StagedRefJob {
    pub(super) item: usize,
    pub(super) job: ref_jobs::NewJob,
}

pub(super) struct PlannedCaptureItem {
    pub(super) result: CaptureItemResult,
    /// Ordered clip plans for this item, in draft order: one per `%c`
    /// site, parent first then each child line that owns a `%c`.
    pub(super) clip_plans: Vec<capture_clip::ClipPlan>,
    /// Pomodoro block touches this item reported. The batch loop feeds
    /// them to the block tracker; this field is never serialized.
    pub(super) pomodoro_refs: Vec<PomodoroBlockRef>,
    /// Parent-task touches this item reported. The batch loop feeds them
    /// to the task tracker; this field is never serialized.
    pub(super) task_block_refs: Vec<TaskBlockRef>,
    /// Project-note move landings for tracker forwarding. The batch loop
    /// remaps tracked roots before ordinary forwarding; never serialized.
    pub(super) project_move_landings: Vec<ProjectMoveLanding>,
    /// Pre-close requirement forests for managed Done items, in close
    /// order. Empty when this item did not close an eligible owner.
    pub(super) req_owners:
        Vec<crate::native::task_complete::req_close::ReqCloseOwner>,
    /// Pomodoro-close continuation for pulled carries. `None` on `!`
    /// and on items that did not close a Pomodoro.
    pub(super) req_closing: Option<ReqClosingPlacement>,
}

/// Closing-target coordinates captured after ordinary successors, for
/// the requirement pull-in post-pass. `day_text` is the staged day
/// whose line numbers `closing` uses.
#[derive(Debug, Clone)]
pub(super) struct ReqClosingPlacement {
    pub(super) closing: crate::native::task_complete::ClosingContext,
    pub(super) day_text: String,
}

#[derive(Clone)]
pub(super) enum FanoutClipboardRead {
    Current(String),
    History(capture_clip::AgreedClipboardHistory),
}

/// One live read, one largest-count history read, and one load per saved
/// clip, shared by every item in the capture invocation. A draft with only
/// `%c` items never reads history, and one with only saved clips never reads
/// the clipboard; dry runs share the same snapshot as real runs.
pub(super) struct ClipSnapshot {
    max_history_count: Option<usize>,
    live: Option<Result<String, String>>,
    history: Option<
        Result<
            capture_clip::AgreedClipboardHistory,
            capture_clip::ClipboardHistoryError,
        >,
    >,
    pins: HashMap<
        capture_clip::ClipPinName,
        Result<capture_clip::ClipPin, capture_clip::ClipPinError>,
    >,
    selected_values: Vec<String>,
}

impl ClipSnapshot {
    #[cfg(test)]
    pub(super) fn empty() -> Self {
        Self {
            max_history_count: None,
            live: None,
            history: None,
            pins: HashMap::new(),
            selected_values: Vec::new(),
        }
    }

    fn for_batch(
        request: &CaptureRequest,
        parsed_items: &[ParsedCaptureItem],
    ) -> Self {
        // The largest live count after `--clip` injection; none under
        // `--no-clip`, where no provider runs. A saved clip has its own
        // values, so it never widens the history read.
        let max_history_count = if request.no_clip {
            None
        } else {
            parsed_items
                .iter()
                .flat_map(|item| effective_clip_requests(&item.parsed, request))
                .filter_map(|clip| match clip.source {
                    ClipSource::History { count } => Some(count.get()),
                    ClipSource::Current
                    | ClipSource::Pinned(_)
                    | ClipSource::Pending { .. } => None,
                })
                .max()
        };
        Self {
            max_history_count,
            live: None,
            history: None,
            pins: HashMap::new(),
            selected_values: Vec::new(),
        }
    }

    fn live_value(&mut self) -> Result<String, String> {
        if self.live.is_none() {
            self.live = Some(capture_clip::read_clipboard());
        }
        self.live
            .as_ref()
            .expect("live clipboard read just cached")
            .clone()
    }

    /// Load `name` once per batch and plan one site from it. Its values join
    /// the digest in site order, exactly as a live site's do.
    pub(super) fn plan_pin(
        &mut self,
        name: &capture_clip::ClipPinName,
        plan: impl FnOnce(
            &capture_clip::ClipPin,
        ) -> Result<
            capture_clip::ClipPlan,
            capture_clip::ClipPinError,
        >,
    ) -> Result<capture_clip::ClipPlan, capture_clip::ClipPinError> {
        let pin = self
            .pins
            .entry(name.clone())
            .or_insert_with(|| capture_clip::ClipPinStore::open().load(name))
            .as_ref()
            .map_err(Clone::clone)?;
        let planned = plan(pin)?;
        self.selected_values
            .extend(pin.contents.texts().map(str::to_string));
        Ok(planned)
    }

    fn digest(&self) -> Option<String> {
        if self.selected_values.is_empty() {
            return None;
        }
        let canonical = serde_json::to_vec(&self.selected_values)
            .expect("clipboard string array serializes as JSON");
        Some(capture_clip::sha256_hex(&canonical))
    }
}

pub(super) fn plan_capture_batch(
    request: &CaptureRequest,
    routing: Option<&UrlRoutingPolicy>,
) -> Result<PlannedCaptureBatch, CaptureError> {
    plan_capture_batch_with_config_path(request, routing, None)
}

#[cfg(test)]
pub(super) fn plan_capture_batch_with_sase_blocks(
    request: &CaptureRequest,
    routing: Option<&UrlRoutingPolicy>,
) -> Result<PlannedCaptureBatch, CaptureError> {
    plan_capture_batch_inner(request, routing, None, None, true)
}

/// Plan a batch from crate-internal typed items, skipping capture draft parse.
/// Relate uses this so locator identities never masquerade as route tokens.
pub(super) fn plan_capture_batch_from_items(
    request: &CaptureRequest,
    items: Vec<ParsedCaptureItem>,
) -> Result<PlannedCaptureBatch, CaptureError> {
    plan_capture_batch_inner(request, None, None, Some(items), false)
}

pub(super) fn plan_capture_batch_with_config_path(
    request: &CaptureRequest,
    routing: Option<&UrlRoutingPolicy>,
    config_path: Option<&Path>,
) -> Result<PlannedCaptureBatch, CaptureError> {
    plan_capture_batch_inner(request, routing, config_path, None, true)
}

fn plan_capture_batch_inner(
    request: &CaptureRequest,
    routing: Option<&UrlRoutingPolicy>,
    config_path: Option<&Path>,
    typed_items: Option<Vec<ParsedCaptureItem>>,
    sase_blocks: bool,
) -> Result<PlannedCaptureBatch, CaptureError> {
    let _request_scope = super::request_context::RequestScope::enter();
    // Plan, and once more when the guess which agents wait was wrong. Only a
    // draft asks for a pick, so typed items are never planned again here.
    let plan = |typed_items, bare| {
        let once = |typed_items, held: Option<&Held>| {
            plan_capture_batch_once(
                request,
                routing,
                config_path,
                typed_items,
                sase_blocks,
                bare,
                held,
            )
        };
        let batch = once(typed_items, None)?;
        match &batch.held_instead {
            Some(held) => once(None, Some(held)),
            None => Ok(batch),
        }
    };
    let batch = plan(typed_items, BareClose::File)?;
    if keeps_bare_filing(request, &batch)? {
        return Ok(batch);
    }
    // Typed items close no question by name, so this was a draft.
    plan(None, BareClose::Refuse)
}

fn plan_capture_batch_once(
    request: &CaptureRequest,
    routing: Option<&UrlRoutingPolicy>,
    config_path: Option<&Path>,
    typed_items: Option<Vec<ParsedCaptureItem>>,
    sase_blocks: bool,
    bare: BareClose,
    held: Option<&Held>,
) -> Result<PlannedCaptureBatch, CaptureError> {
    // One shared lazy request context per dry-run: a single settings read,
    // a single theme Catalog, and a single resolver index across the
    // planner and the budget's before/after close vaults. The scope holds
    // those caches for this batch only; nested batches keep the outer
    // facts, and drop clears so a later resolve on this thread cannot
    // reuse them. Staged overlays stay in the planner/vaults.
    let _request_scope = super::request_context::RequestScope::enter();
    let route_scope_config_path = config_path
        .map(Path::to_path_buf)
        .unwrap_or_else(config::config_path);
    // One read of the config for the route scopes and the batch's task-tag
    // catalog, which parse and the splice share.
    let (route_scope_config, task_tags_config) =
        config::load_route_scopes_and_task_tags(&route_scope_config_path);
    let task_tag_catalog = &task_tags_config.catalog;
    let agents_config = config::load_agents_config(&route_scope_config_path)
        .unwrap_or_default();
    // A forced `-r` route is an allowed explicit ref parent; every other
    // forced destination or clip flag keeps the item a task.
    // Forced `--route/--section/--task/--task-ref/--drawer` modes keep
    // `@tokens` literal, so no list header is recognized there.
    let forced_literal = request.forced_route.is_some()
        || request.forced_section.is_some()
        || request.forced_sub_bullet_target.is_some()
        || request.forced_drawer.is_some();
    // One memoized record route policy per batch: lexical candidates
    // first, so ordinary drafts skip filesystem reads.
    let record_policy = super::super::capture_record::record_policy_for_draft(
        &request.bob_dir,
        &request.raw_text,
    );
    let notebook_policy = if let Some(route) = request.forced_route.as_deref() {
        super::super::capture_notebooks::notebook_policy_for_forced_route(
            &request.bob_dir,
            route,
        )
    } else if forced_literal {
        super::super::capture_language::NotebookRoutePolicy::absent()
    } else {
        super::super::capture_notebooks::notebook_policy_for_draft(
            &request.bob_dir,
            &request.raw_text,
        )
    };
    let notebook_policy_for_parse = match request.forced_route.as_deref() {
        Some(route) => notebook_policy.get(route).is_some(),
        None => !forced_literal,
    };
    let question_policy =
        question_policy_for_draft(&request.bob_dir, &request.raw_text);
    let options = CaptureParseOptions {
        // A forced clipboard request keeps bare URLs on the task path. Keep
        // record claiming enabled so a claimed record can refuse `--clip`
        // before the clipboard is read.
        url_routing: if request.forced_clip.is_some() {
            None
        } else {
            routing
        },
        record_policy: (!forced_literal).then_some(&record_policy),
        question_policy: Some(&question_policy),
        notebook_policy: notebook_policy_for_parse.then_some(&notebook_policy),
        explicit_destination: request.forced_section.is_some()
            || request.forced_sub_bullet_target.is_some()
            || request.forced_drawer.is_some(),
        has_global_destination: false,
        recognize_lists: !forced_literal,
        global_route: None,
        forced_task: match request.forced_sub_bullet_target.as_ref() {
            Some(SubBulletTarget::BlockId(id)) => Some(id.as_str()),
            _ => None,
        },
        forced_drawer: request.forced_drawer.as_deref(),
        priority_level_count:
            crate::native::config::loaded_priority_level_count(),
        route_scopes: Some(&route_scope_config.scopes),
        task_tags: Some(task_tag_catalog),
        agents: Some(&agents_config),
        sase_blocks,
        allow_empty_sase_preload: request.dry_run && sase_blocks,
    };
    // `bob task relate` hands over typed items; its label takes no pipes.
    let one_off_form = if typed_items.is_some() {
        OneOffForm::Hide
    } else {
        OneOffForm::Pipes
    };
    let mut parsed_draft = if let Some(items) = typed_items {
        capture_language::ParsedCaptureDraft {
            global: None,
            items,
            warnings: Vec::new(),
            template: None,
            expanded_text: None,
        }
    } else {
        parse_capture_draft_with_options(
            &request.raw_text,
            request.forced_route.as_deref(),
            request.forced_section.as_deref(),
            &options,
        )
        .map_err(|error| {
            super::transfer::prefer_missing_source(error, request, &options)
        })?
    };
    let now = bob_env::current_datetime();
    let today = now.date();
    let mut dependency_ctx =
        DependencyContext::with_now(&request.bob_dir, today, now);
    // A plan that is told which agents wait has nothing left to judge.
    let may_be_held = match held {
        Some(_) => Vec::new(),
        None => {
            super::machine::may_be_held(&parsed_draft.items, &agents_config)
        }
    };
    let held = match held {
        Some(held) => held.clone(),
        None => super::agent_waits::guess(
            &dependency_ctx,
            &request.bob_dir,
            &parsed_draft.items,
            &may_be_held,
        ),
    };
    let mut machine_picks = super::machine::resolve(
        &mut parsed_draft.items,
        &agents_config,
        request.dry_run,
        &held,
        &mut parsed_draft.warnings,
    )?;
    parsed_draft
        .warnings
        .extend(route_scope_config.warnings.iter().cloned());
    parsed_draft
        .warnings
        .extend(task_tags_config.warnings.iter().cloned());
    if parsed_draft.template.is_some() && request.forced_clip.is_some() {
        return Err(CaptureError::usage_code(
            capture_language::clip_placement::template_clip_error(),
            "template_clipboard",
        ));
    }
    if parsed_draft.global.is_some()
        && !request.forced_destination_flags.is_empty()
    {
        return Err(CaptureError::usage(competing_destination_error(
            &request.forced_destination_flags,
        )));
    }
    // The parser may read the policy again at the end. Give a copy to one
    // context that carries that schema and the invocation's lazy folder
    // catalog through every record item.
    let mut record_context =
        super::super::capture_record::CaptureRecordContext::new(
            record_policy.clone(),
            &request.bob_dir,
        );
    // Planning teaches its own copy about the notebooks this draft creates.
    let mut planned_notebooks = notebook_policy.clone();
    let template = parsed_draft.template;
    let expanded_text = parsed_draft.expanded_text;
    let template_rows = parsed_draft
        .items
        .iter()
        .map(|item| item.template_row.clone())
        .collect();
    let mut parsed_items = parsed_draft.items;
    // Answered `- ^^` picks shift a project's bullets before it is planned,
    // so each bullet keeps the index the draft graph knows it by.
    for item in &mut parsed_items {
        if matches!(item.parsed.kind, CaptureKind::ProjectNote { .. }) {
            for (row, bullet) in item.parsed.sub_bullets.iter_mut().enumerate()
            {
                bullet.draft_row = Some(row);
            }
        }
    }
    super::idea_home::refuse_new_content(
        request,
        &notebook_policy,
        parsed_draft
            .global
            .as_ref()
            .map(|global| global.route.as_str()),
        &parsed_items,
    )?;
    // From here on every address names the note that holds its task.
    super::idea_home::locate_addresses(request, &mut parsed_items)?;
    // Draft-local pre-pass (grammar 53): standalone trailing `^id`
    // naming and the `DraftTargetTable` with every refusal. Backward
    // references resolve to staged identities in Pass 1; forward
    // references wait for Pass 2 once both endpoints exist. The
    // parse-time diagnostics are final and shared with `capture-parse`.
    let draft_plan = draft_local_pre_pass(&request.bob_dir, &parsed_items)?;
    let row_claims = capture_language::row_ids::execution_claims(
        &parsed_items,
        request.forced_sub_bullet_target.as_ref(),
    );
    refuse_taken_row_ids(&request.bob_dir, &row_claims)?;
    let tags_agent = parsed_items.iter().any(super::agent_needs::tags_agent);
    // Albums never host tasks: an explicit `--route`, a draft-wide
    // `@@route`, or an inline `@route` naming an album refuses before
    // anything stages, leaving files unchanged.
    if let Some(route) = request.forced_route.as_deref() {
        if let Some(error) = taskless_home_refusal(
            &request.bob_dir,
            record_context.policy(),
            route,
        ) {
            return Err(error);
        }
        let has_prose_task = parsed_items
            .iter()
            .any(|item| is_prose_guarded_task_kind(&item.parsed.kind));
        if has_prose_task
            && let Some(error) =
                prose_task_home_refusal(&request.bob_dir, route)
        {
            return Err(error);
        }
    }
    if let Some(global) = parsed_draft.global.as_ref() {
        let inherits = parsed_items.iter().any(|item| {
            item.parsed.route.is_none()
                && is_album_guarded_task_kind(&item.parsed.kind)
        });
        if inherits
            && let Some(error) = taskless_home_refusal(
                &request.bob_dir,
                record_context.policy(),
                &global.route,
            )
        {
            return Err(error);
        }
        let inherits_prose_task = parsed_items.iter().any(|item| {
            item.parsed.route.is_none()
                && is_prose_guarded_task_kind(&item.parsed.kind)
        });
        if inherits_prose_task
            && let Some(error) =
                prose_task_home_refusal(&request.bob_dir, &global.route)
        {
            return Err(error);
        }
    }
    let gmail_context = parsed_items
        .iter()
        .any(|item| {
            if matches!(
                item.parsed.kind,
                CaptureKind::RecordNote { .. }
                    | CaptureKind::RecordUpdate { .. }
                    | CaptureKind::NotebookNote { .. }
                    | CaptureKind::NotebookSubNote { .. }
                    | CaptureKind::NotebookCreate { .. }
            ) {
                return false;
            }
            !crate::native::gmail::ids::find_gmail_urls(&item.parsed.body)
                .is_empty()
                || item.parsed.sub_bullets.iter().any(|bullet| {
                    !crate::native::gmail::ids::find_gmail_urls(&bullet.body)
                        .is_empty()
                })
        })
        .then(|| {
            crate::native::gmail::capture::OfflineContext::load(
                &request.bob_dir,
            )
        });
    let gmail_previews: Vec<_> = parsed_items
        .iter_mut()
        .map(|item| {
            if matches!(
                item.parsed.kind,
                CaptureKind::RecordNote { .. }
                    | CaptureKind::RecordUpdate { .. }
                    | CaptureKind::NotebookNote { .. }
                    | CaptureKind::NotebookSubNote { .. }
                    | CaptureKind::NotebookCreate { .. }
            ) {
                return Vec::new();
            }
            let Some(context) = &gmail_context else {
                return Vec::new();
            };
            let mut previews = context.rewrite(&mut item.parsed.body);
            for bullet in &mut item.parsed.sub_bullets {
                previews.extend(context.rewrite(&mut bullet.body));
            }
            previews
        })
        .collect();

    let mut warnings: Vec<CaptureWarning> = parsed_draft
        .warnings
        .into_iter()
        .map(CaptureWarning::Text)
        .collect();
    let global_destination =
        parsed_draft.global.map(|global| GlobalDestinationSummary {
            route: global.route,
        });
    let roll_seed = config::roll_seed();
    let mut planner = CaptureBatchPlanner::default();
    if !request.dry_run {
        planner.id_reservations =
            collect_done::BlockIdReservations::for_vault(&request.bob_dir);
    }
    let mut questions = DraftQuestions::file(
        request,
        &parsed_items,
        bare,
        now,
        &dependency_ctx,
        &mut planner,
    )?;
    if parsed_items.iter().any(|item| item.parsed.snooze.is_some()) {
        super::snooze::guard_settings(
            &mut planner,
            &request.bob_dir,
            config_path,
        )?;
    }
    for (relative, source) in notebook_policy.metadata_sources() {
        planner
            .guard_merge_read(&request.bob_dir.join(relative), source.clone());
    }
    let mut clip_reservations = capture_clip::ClipReservations::default();
    let mut clip_snapshot = ClipSnapshot::for_batch(request, &parsed_items);
    let mut fanout_warning_messages: HashMap<usize, HashSet<String>> =
        HashMap::new();
    let mut items = Vec::new();
    let day_file = pomodoro::day_file_for(&request.bob_dir);
    let day_relative =
        capture_pomodoros::relative_day_file(&day_file, &request.bob_dir);
    let mut block_tracker = PomodoroBlockTracker::new(day_relative.clone());
    let task_settings = note_tasks::read_settings(&request.bob_dir);
    let tasks_plugin_settings =
        crate::native::task_status_hooks::read_tasks_settings(&request.bob_dir);
    let mut task_tracker = TaskBlockTracker::new(task_settings.clone());
    let mut section_tracker = SectionBlockTracker::new(task_settings.clone());
    let mut preview_marks = PreviewMarks::new(
        &request.bob_dir,
        task_settings.clone(),
        agents_config.clone(),
    );
    // Clip provenance for block rows; idle unless an item carries `%c`.
    let mut clip_lines = super::clip_blocks::ClipLineTracker::default();
    // Every typed relation of the batch, project rows included. Links bob
    // writes on its own never pass through here. A new label without a
    // sentence refuses the whole batch, before anything is staged; other
    // advice is reported after what the labels do.
    let label_facts = LabelFacts::new(&request.bob_dir);
    let label_warnings = check_label_descriptions(
        &label_facts,
        &dependency_ctx,
        parsed_items.iter().flat_map(|item| {
            typed_relations(&item.parsed).map(|relation| TypedLabel {
                relation,
                place: relation
                    .span
                    .filter(|_| item.template_row.is_none())
                    .map(|span| (item.index + 1, span)),
            })
        }),
        one_off_form,
    )?;
    // Reserve every explicit draft ID before any mint runs, so an
    // earlier minted ID can never take a later item's authored `^id`.
    for (relative, id) in &draft_plan.explicit_reserves {
        dependency_ctx.reserve_block_id(relative.clone(), id.clone());
    }
    for claim in &row_claims {
        dependency_ctx.reserve_block_id(
            relative_target(Some(&claim.note)),
            claim.id.clone(),
        );
    }
    // Staged identity per draft task: the canonical note path and block
    // ID of each task this capture created, a new project's rows
    // included. Backward edges rewrite against it as their targets
    // stage; Pass 2 uses it for forward edges. `draft_item_at` maps a
    // draft position to the planned-item index, which can diverge from
    // draft order when a group or ref item skips the ordinary writer.
    let mut draft_identities = DraftIdentities::new();
    let mut draft_item_at: HashMap<usize, usize> = HashMap::new();
    // Links that wait for Pass 2, by the project that asked for them.
    let mut held_projects: Vec<HeldProject> = Vec::new();
    let mut task_theme_context =
        CaptureTaskThemeContext::new(&request.bob_dir, today, now, config_path);
    let mut all_project_moves: Vec<ProjectMoveLanding> = Vec::new();
    let mut ref_assignments = assign_ref_verdicts(request, &parsed_items);
    if let Some(error) =
        ref_parent_required_refusal(request, &parsed_items, &ref_assignments)
    {
        return Err(error);
    }
    let mut staged_jobs = Vec::new();
    let ref_parents = OnceCell::new();
    // Per-item day text for keep-moving group invalidation (KM21); empty
    // until some item reports a keep-moving offer.
    let mut keep_moving_trace = KeepMovingTrace::default();

    // Move-choice `cli-execute` pre-pass: build slots from the pre-item
    // staged parent, enforce refusals, mint ID-less picks into the staged
    // parent, and splice synthetic `via: Choice` moves at the `^^` slot.
    // The final report is precomputed here; item planning executes the
    // spliced moves, so no post-loop rebuild is needed.
    let move_choice_report = super::move_choice::prepare_move_choice(
        request,
        &mut parsed_items,
        &mut planner,
        today,
        &mut dependency_ctx,
        &mut warnings,
    )?;

    let mut item_start = 0;
    // Windows earlier past runs in this capture already recorded, for the
    // same-capture trim/erase/split refusal.
    refuse_took_item_count(request, &parsed_items)?;
    let mut recorded_past_windows: Vec<(i64, i64)> = Vec::new();
    // Hidden `--expect-past-windows` stale-preview guard: expected windows in
    // draft member order, consumed as past runs resolve.
    let expect_list: Option<Vec<String>> =
        request.expect_past_windows.as_deref().map(|raw| {
            raw.split(',').map(|part| part.trim().to_string()).collect()
        });
    let mut expect_index: usize = 0;
    let mut last_expect_guard: Option<(String, String)> = None;
    while item_start < parsed_items.len() {
        let first = &parsed_items[item_start];
        let group_key = first.fanout.as_ref().map(|_| first.index);
        let mut group_end = item_start + 1;
        if let Some(first_fanout) = first.fanout.as_ref() {
            while group_end < parsed_items.len() {
                let candidate = &parsed_items[group_end];
                let same_group = candidate.index == first.index
                    && candidate.fanout.as_ref().is_some_and(|fanout| {
                        fanout.line == first_fanout.line
                            && fanout.count == first_fanout.count
                    });
                if !same_group {
                    break;
                }
                group_end += 1;
            }
        }
        if group_end - item_start > 1 {
            validate_fanout_target_group(
                request,
                &mut planner,
                &parsed_items[item_start..group_end],
            )?;
        }
        // Record stacks (`x=` runs) plan atomically at the first member:
        // preflight validates the whole stack against pre-stack history,
        // then members resolve/record in typed order with per-member
        // begin/track so later members see staged predecessors.
        if let CaptureKind::PomodoroPast { spec } =
            &parsed_items[item_start].parsed.kind
        {
            if spec.stack.index != 1 {
                return Err(CaptureError::io(
                    "record stack invariant failed: past member outside its stack",
                ));
            }
            let size = spec.stack.size as usize;
            if item_start + size > parsed_items.len() {
                return Err(CaptureError::io(
                    "record stack invariant failed: short stack",
                ));
            }
            for offset in 0..size {
                if !matches!(
                    parsed_items[item_start + offset].parsed.kind,
                    CaptureKind::PomodoroPast { .. }
                ) {
                    return Err(CaptureError::io(
                        "record stack invariant failed: stack broken",
                    ));
                }
            }
            // Collect specs/bodies for preflight.
            let mut stack_specs = Vec::new();
            let mut stack_bodies = Vec::new();
            for offset in 0..size {
                match &parsed_items[item_start + offset].parsed.kind {
                    CaptureKind::PomodoroPast { spec } => {
                        stack_specs.push(spec.clone());
                        stack_bodies.push(
                            parsed_items[item_start + offset]
                                .parsed
                                .body
                                .clone(),
                        );
                    }
                    _ => unreachable!(),
                }
            }
            let pinned = stack_specs
                .first()
                .and_then(|spec| spec.stack.pin)
                .is_some();
            // Pinned runs resolve against the staged snapshot just before
            // the run; unpinned runs keep the current order and code path
            // exactly (preflight before the snapshot, same errors/bytes).
            let (preflight, pre_stack_contents) = if pinned {
                // Pre-stack snapshot first, using the existing daily-note
                // error path.
                if !planner.currently_exists(&day_file).map_err(
                    |mut error| {
                        let item_number = parsed_items[item_start].index + 1;
                        let ctx = capture_error_context(
                            item_number,
                            &parsed_items[item_start],
                        );
                        error.message = format!("{}: {}", ctx, error.message);
                        error
                    },
                )? {
                    let item_number = parsed_items[item_start].index + 1;
                    let ctx = capture_error_context(
                        item_number,
                        &parsed_items[item_start],
                    );
                    let rel = super::pomodoro_close::close_day_relative(
                        &request.bob_dir,
                        &super::pomodoro::day_file_for(&request.bob_dir),
                    );
                    return Err(CaptureError::io(format!(
                        "{ctx}: no future Pomodoro to record: today's daily note `{rel}` does not exist"
                    )));
                }
                let pre_stack_contents =
                    planner.read_existing(&day_file).map_err(|mut error| {
                        let item_number = parsed_items[item_start].index + 1;
                        let ctx = capture_error_context(
                            item_number,
                            &parsed_items[item_start],
                        );
                        error.message = format!("{}: {}", ctx, error.message);
                        error
                    })?;
                let preflight = super::pomodoro_past::compute_pinned_preflight(
                    &stack_specs,
                    now,
                    today,
                    &pre_stack_contents,
                )
                .map_err(|mut error| {
                    let item_number = parsed_items[item_start].index + 1;
                    let ctx = capture_error_context(
                        item_number,
                        &parsed_items[item_start],
                    );
                    error.message = format!("{}: {}", ctx, error.message);
                    error
                })?;
                (preflight, pre_stack_contents)
            } else {
                let preflight = super::pomodoro_past::compute_preflight(
                    &stack_specs,
                    now,
                    today,
                )
                .map_err(|mut error| {
                    let item_number = parsed_items[item_start].index + 1;
                    let ctx = capture_error_context(
                        item_number,
                        &parsed_items[item_start],
                    );
                    error.message = format!("{}: {}", ctx, error.message);
                    error
                })?;
                // Pre-stack snapshot for the guard (earlier batch items staged).
                if !planner.currently_exists(&day_file).map_err(
                    |mut error| {
                        let item_number = parsed_items[item_start].index + 1;
                        let ctx = capture_error_context(
                            item_number,
                            &parsed_items[item_start],
                        );
                        error.message = format!("{}: {}", ctx, error.message);
                        error
                    },
                )? {
                    let item_number = parsed_items[item_start].index + 1;
                    let ctx = capture_error_context(
                        item_number,
                        &parsed_items[item_start],
                    );
                    let rel = super::pomodoro_close::close_day_relative(
                        &request.bob_dir,
                        &super::pomodoro::day_file_for(&request.bob_dir),
                    );
                    return Err(CaptureError::io(format!(
                        "{ctx}: no future Pomodoro to record: today's daily note `{rel}` does not exist"
                    )));
                }
                let pre_stack_contents =
                    planner.read_existing(&day_file).map_err(|mut error| {
                        let item_number = parsed_items[item_start].index + 1;
                        let ctx = capture_error_context(
                            item_number,
                            &parsed_items[item_start],
                        );
                        error.message = format!("{}: {}", ctx, error.message);
                        error
                    })?;
                (preflight, pre_stack_contents)
            };
            if let Some(expected) = expect_list.as_ref() {
                for member in &preflight.members {
                    let actual = member.range_text.clone();
                    let raw = member.spec.raw.clone();
                    let want = expected.get(expect_index);
                    let matched = want.is_some_and(|entry| {
                        is_valid_expect_window(entry) && entry == &actual
                    });
                    if !matched {
                        return Err(CaptureError::past_windows_changed(
                            expect_guard_message(&raw, &actual),
                        ));
                    }
                    last_expect_guard = Some((raw, actual));
                    expect_index += 1;
                }
            }
            let pin_ref = preflight.pin.as_ref();
            let trim_plans = super::pomodoro_past::preflight_overlaps(
                &preflight,
                &pre_stack_contents,
                &stack_specs,
                pin_ref,
                &recorded_past_windows,
            )
            .map_err(|mut error| {
                let item_number = parsed_items[item_start].index + 1;
                let ctx = capture_error_context(
                    item_number,
                    &parsed_items[item_start],
                );
                error.message = format!("{}: {}", ctx, error.message);
                error
            })?;
            // Each trim is one structured warning and one `trimmed` block
            // role; each trim's JSON lives on its first overlapping member.
            for trim in &trim_plans {
                let calendar_suffix =
                    if trim.calendar { " (calendar)" } else { "" };
                let message = format!(
                    "took {}m from {} · {} → {} ({}m){calendar_suffix} · line {}",
                    trim.taken,
                    trim.name,
                    trim.before,
                    trim.after,
                    trim.remaining,
                    trim.line,
                );
                warnings.push(CaptureWarning::Structured(
                    super::output::StructuredCaptureWarning {
                        code: "pomodoro_past_trim",
                        label: None,
                        count: None,
                        message,
                    },
                ));
            }
            // Record members in typed order, one batch item at a time. Trims
            // stage inside the stack's first item so block tracking sees the
            // original span versus the filed result; the whole batch still
            // rolls back on any later failure.
            for (offset, member) in preflight.members.iter().enumerate() {
                let parsed_item = parsed_items[item_start + offset].clone();
                let fanout_context = parsed_item.fanout.clone();
                let item_list = parsed_item.list.clone();
                let item_number = parsed_item.index + 1;
                let error_context =
                    capture_error_context(item_number, &parsed_item);
                let pre_day = planner.peek_text(&day_file);
                planner.begin_item(pre_day.clone());
                clip_lines.begin_item(
                    &planner,
                    item_may_clip(&parsed_item.parsed, request),
                );
                if offset == 0 && !trim_plans.is_empty() {
                    super::pomodoro_past::stage_trim_plans(
                        &mut planner,
                        &day_file,
                        &trim_plans,
                    )
                    .map_err(|mut error| {
                        error.message =
                            format!("{error_context}: {}", error.message);
                        error
                    })?;
                }
                let pre_tasks = task_tracker.snapshot_pre(&planner);
                let staged = planner.read_existing(&day_file).map_err(
                    |mut error: CaptureError| {
                        error.message =
                            format!("{error_context}: {}", error.message);
                        error
                    },
                )?;
                let clock_pinned = stack_specs.iter().any(|spec| {
                    spec.segment
                        .as_ref()
                        .is_some_and(|segment| segment.is_clock())
                });
                let target = if clock_pinned {
                    super::pomodoro_past::resolve_clock_member_target(
                        &staged,
                        &member.spec,
                    )
                } else {
                    super::pomodoro_past::resolve_member_target(
                        &staged,
                        &member.spec,
                        "",
                    )
                }
                .map_err(|mut error| {
                    error.message =
                        format!("{error_context}: {}", error.message);
                    error
                })?;
                let member_trims: Vec<super::output::PomodoroPastTrimJson> =
                    trim_plans
                        .iter()
                        .filter(|trim| trim.first_member == offset)
                        .map(|trim| super::output::PomodoroPastTrimJson {
                            line: trim.line,
                            name: trim.name.clone(),
                            before: trim.before.clone(),
                            after: trim.after.clone(),
                            minutes: trim.taken,
                            clock: trim.clock.clone(),
                            calendar: trim.calendar,
                        })
                        .collect();
                let mut planned = super::pomodoro_past::record_one_member(
                    request,
                    &stack_bodies[offset],
                    member,
                    target,
                    &preflight,
                    &mut planner,
                    &mut warnings,
                    &mut dependency_ctx,
                    &mut task_theme_context,
                    today,
                    &super::pomodoro::day_file_for(&request.bob_dir),
                    &super::pomodoro_close::close_day_relative(
                        &request.bob_dir,
                        &super::pomodoro::day_file_for(&request.bob_dir),
                    ),
                    member_trims,
                    &mut clip_reservations,
                    &mut clip_snapshot,
                    &mut preview_marks,
                )
                .map_err(|mut error| {
                    error.message =
                        format!("{error_context}: {}", error.message);
                    error
                })?;
                // All trimmed edges ride on the stack's first item for block
                // tracking; the tracker forwards them through later filings.
                // JSON trims stay per first overlapping member above. The
                // headline bytes changed, so pin `after` by text search
                // instead of the line map.
                if offset == 0 && !trim_plans.is_empty() {
                    let post_text =
                        planner.read_existing(&day_file).unwrap_or_default();
                    let post_lines: Vec<&str> = post_text.lines().collect();
                    for trim in &trim_plans {
                        let before_idx = trim.line.saturating_sub(1);
                        let after_idx = post_lines
                            .iter()
                            .position(|line| {
                                *line == trim.new_headline.as_str()
                            })
                            .unwrap_or(before_idx);
                        planned
                            .pomodoro_refs
                            .push(super::pomodoro_blocks::PomodoroBlockRef::at(
                            super::pomodoro_blocks::PomodoroBlockRole::Trimmed,
                            before_idx,
                            after_idx,
                        ));
                    }
                }
                planned.result.list = item_list;
                planned.result.fanout = fanout_context;
                planned.result.consumed_links = planner.take_consumed_links();
                planned.result.normalize_dependency_updates();
                if let Some(warning) = warning_from_item(&planned.result) {
                    warnings.push(warning);
                }
                if let Some(warning) =
                    in_progress_warning_from_item(&planned.result)
                {
                    warnings.push(warning);
                }
                let refs = std::mem::take(&mut planned.pomodoro_refs);
                match planner.loaded_texts(&day_file) {
                    Some((original, current)) => {
                        let pre = pre_day.unwrap_or(original);
                        block_tracker.track_item(
                            Some(&pre),
                            Some(&current),
                            refs,
                        );
                    }
                    None => {
                        debug_assert!(
                            refs.is_empty(),
                            "pomodoro block refs without a loaded day file"
                        );
                    }
                }
                let task_refs = std::mem::take(&mut planned.task_block_refs);
                let move_landings =
                    std::mem::take(&mut planned.project_move_landings);
                for landing in &move_landings {
                    if let Some(old_block_id) = landing.old_block_id.as_deref()
                    {
                        planner.remap_created_task(
                            &landing.source,
                            old_block_id,
                            &landing.dest,
                            landing.new_block_id.as_deref(),
                        );
                    }
                }
                all_project_moves.extend(move_landings.iter().cloned());
                task_tracker.remap_project_moves(&planner, &move_landings);
                task_tracker.remap_transfer_moves(
                    &request.bob_dir,
                    &planned.result.transfer_move_output.moves,
                    &task_refs,
                );
                task_tracker.track_item(&planner, &pre_tasks, task_refs);
                task_tracker.track_merge_origins(
                    &request.bob_dir,
                    &planned.result.relation_merge_output.merge_line_origins,
                );
                task_tracker.mark_transfer_move_origins(
                    &request.bob_dir,
                    &planned.result.transfer_move_output.moves,
                );
                section_tracker.track_item(&planned.result, &request.bob_dir);
                keep_moving_trace.record(
                    items.len(),
                    &planned,
                    &planner,
                    &day_file,
                );
                planned.result.gmail = gmail_previews[items.len()].clone();
                items.push(planned);
                settle_latest_idless_offer_ordinals(
                    &mut items,
                    &mut planner,
                    &request.bob_dir,
                    &tasks_plugin_settings,
                );
                track_item_clip_lines(&mut clip_lines, &planner, &items);
            }
            for member in &preflight.members {
                recorded_past_windows.push((member.start_min, member.end_min));
            }
            item_start += size;
            continue;
        }
        for (offset, mut parsed_item) in parsed_items[item_start..group_end]
            .iter()
            .cloned()
            .enumerate()
        {
            let draft_position = item_start + offset;
            // Pass 1: rewrite this item's backward draft edges to
            // pre-resolved vault locators and strip forward edges so
            // the ordinary writers never see an unstaged target.
            let draft_item = DraftOccurrence::item(draft_position);
            let forward_blocked =
                draft_plan.forward_blocked.contains(&draft_item);
            // One-off `||` labels hide after the notes commit succeeds. The
            // hides ride the plan so dry runs preview them; the commit
            // appends one `relation_label.hide` per distinct key that is
            // not already hidden. Counts come from the pre-capture catalog.
            // Read the modifiers as typed: Pass 2 writes some of them later.
            let (label_hides, hide_warnings) = plan_relation_label_hides(
                &label_facts,
                &dependency_ctx,
                typed_relations(&parsed_item.parsed),
            );
            rewrite_pass1_draft_refs(
                &draft_plan.table,
                &draft_identities,
                draft_position,
                &mut parsed_item.parsed,
            )
            .map_err(|mut error| {
                let item_number = parsed_item.index + 1;
                let ctx = capture_error_context(item_number, &parsed_item);
                error.message = format!("{ctx}: {}", error.message);
                error
            })?;
            let draft_mint = draft_plan.addressed.contains(&draft_item);
            let existing_task = selected_existing_task(&parsed_item.parsed);
            // The draft graph holds a task and an item that selects it as
            // two nodes, so only the vault check sees a loop through both.
            if existing_task.is_some_and(|id| planner.created_task_named(id)) {
                super::dependencies::mark_draft_vault_touched(&dependency_ctx);
            }
            let selects_one_task = existing_task.is_some()
                && !parsed_item
                    .fanout
                    .as_ref()
                    .is_some_and(|fanout| fanout.count > 1);
            let mut project_rows = plan_project_rows(
                &draft_plan,
                &draft_identities,
                draft_position,
                &parsed_item.parsed,
                &parsed_items[draft_position + 1..],
                &dependency_ctx,
                &mut planner,
                &request.bob_dir,
            )?;
            let fanout_context = parsed_item.fanout.clone();
            let warning_start = warnings.len();
            let start_fit = match &parsed_item.parsed.kind {
                capture_language::CaptureKind::Pomodoro {
                    start: Some(spec),
                    pomodoro_name,
                    ..
                }
                | capture_language::CaptureKind::PomodoroLink {
                    start: Some(spec),
                    pomodoro_name,
                    ..
                } => Some((spec.clone(), pomodoro_name.clone())),
                capture_language::CaptureKind::PomodoroStart {
                    spec,
                    pomodoro_name,
                    ..
                } => Some((spec.clone(), pomodoro_name.clone())),
                _ => None,
            };
            let item_number = parsed_item.index + 1;
            let error_context =
                capture_error_context(item_number, &parsed_item);
            let pre_day = planner.peek_text(&day_file);
            planner.begin_item(pre_day.clone());
            clip_lines.begin_item(
                &planner,
                item_may_clip(&parsed_item.parsed, request),
            );
            let pre_tasks = task_tracker.snapshot_pre(&planner);
            let item_list = parsed_item.list.clone();
            if matches!(parsed_item.parsed.kind, CaptureKind::Ref(_)) {
                let assignment = ref_assignments
                    .remove(&parsed_item.index)
                    .ok_or_else(|| {
                        CaptureError::io(
                        "reference capture invariant failed: missing verdict",
                    )
                    })?;
                if let Some(warning) = assignment.intent.warning.as_ref() {
                    warnings.push(CaptureWarning::Text(warning.clone()));
                }
                let (mut planned, staged) = plan_ref_item(
                    request,
                    parsed_item,
                    assignment,
                    &ref_parents,
                    now,
                )
                .map_err(|mut error| {
                    error.message =
                        format!("{error_context}: {}", error.message);
                    error
                })?;
                planned.result.list = item_list;
                planned.result.fanout = fanout_context;
                planned.result.consumed_links = planner.take_consumed_links();
                if let Some(job) = staged {
                    staged_jobs.push(StagedRefJob {
                        item: items.len(),
                        job,
                    });
                }
                planned.result.gmail = gmail_previews[items.len()].clone();
                items.push(planned);
                settle_latest_idless_offer_ordinals(
                    &mut items,
                    &mut planner,
                    &request.bob_dir,
                    &tasks_plugin_settings,
                );
                track_item_clip_lines(&mut clip_lines, &planner, &items);
                dedupe_fanout_group_warnings(
                    &mut warnings,
                    warning_start,
                    group_key,
                    &mut fanout_warning_messages,
                );
                continue;
            }
            let requested_machine = parsed_item
                .parsed
                .sase_block
                .set()
                .and_then(|set| set.machine.name())
                .map(|name| super::machine::CaptureMachine {
                    machine: name.to_owned(),
                    machine_pick: machine_picks.remove(&draft_position),
                });
            let mut planned = plan_capture_item(
                request,
                parsed_item,
                now,
                today,
                roll_seed,
                &mut planner,
                &task_settings,
                &mut clip_reservations,
                &mut clip_snapshot,
                &mut warnings,
                &mut dependency_ctx,
                config_path,
                &mut record_context,
                &mut planned_notebooks,
                &mut task_theme_context,
                &items,
                &all_project_moves,
                task_tag_catalog,
                &recorded_past_windows,
                draft_mint,
                forward_blocked,
                &mut project_rows,
                &mut preview_marks,
            )
            .map_err(|mut error| {
                error.message = format!("{error_context}: {}", error.message);
                error
            })?;
            planned.result.machine = requested_machine;
            planned.result.relation_label_hides = label_hides;
            warnings.extend(hide_warnings);
            rebind_moved_draft_identities(
                &mut draft_identities,
                &request.bob_dir,
                &planned.project_move_landings,
                &planned.result.transfer_move_output.moves,
            );
            // Record this item's staged identity for the draft's edges: a
            // task this batch created, which the planner's birth set
            // proves, or the one existing task the item selects.
            if let Some(block_id) = planned.result.block_id.clone() {
                let absolute =
                    request.bob_dir.join(&planned.result.relative_target);
                let newborn = planner.task_was_created(&absolute, &block_id);
                // Project-note creations stage their header `^prj` with
                // the new note but never enter the birth set. A note
                // with no vault file is newborn, so its `^prj` is too.
                let project_prj = !newborn
                    && planned.result.kind == "project_note"
                    && block_id == "prj"
                    && !absolute.exists();
                if selects_one_task || newborn || project_prj {
                    draft_identities.insert(
                        draft_item,
                        DraftIdentity {
                            home: PathBuf::from(
                                &planned.result.relative_target,
                            ),
                            block_id,
                            existing: selects_one_task,
                        },
                    );
                }
            }
            held_projects.extend(
                project_rows
                    .held
                    .into_project(items.len(), &planned.result.relative_target),
            );
            for (row, block_id) in project_rows.staged_ids {
                draft_identities.insert(
                    DraftOccurrence::row(draft_position, row),
                    DraftIdentity {
                        home: PathBuf::from(&planned.result.relative_target),
                        block_id,
                        existing: false,
                    },
                );
            }
            // Mark rewritten draft edges in the JSON summaries: every
            // prerequisite or related task this capture created reports
            // `in_draft` with its draft item.
            mark_draft_identities_in_summaries(&mut planned, &draft_identities);
            honor_took_expect_windows(
                request,
                &planned,
                expect_list.as_ref(),
                &mut expect_index,
                &mut last_expect_guard,
                &mut recorded_past_windows,
            )?;
            if let Some((spec, typed_name)) = start_fit {
                let before = pre_day.clone().or_else(|| {
                    planner
                        .loaded_texts(&day_file)
                        .map(|(original, _)| original)
                });
                if let Some(before) = before {
                    let after = planner.read_existing(&day_file)?;
                    let vault = SnapshotCloseVault::from_planner(
                        &planner,
                        &request.bob_dir,
                    );
                    let day_relative =
                        close_day_relative(&request.bob_dir, &day_file);
                    if let Some(updated) = apply_default_fit_to_item(
                        &mut planned,
                        &spec,
                        typed_name.as_deref(),
                        &before,
                        &after,
                        today,
                        now,
                        Some(&vault),
                        Some(Path::new(&day_relative)),
                    )? {
                        planner.stage(&day_file, updated)?;
                    }
                }
            }
            planned.result.list = item_list;
            planned.result.fanout = fanout_context;
            planned.result.consumed_links = planner.take_consumed_links();
            planned.result.normalize_dependency_updates();
            if let Some(warning) = warning_from_item(&planned.result) {
                warnings.push(warning);
            }
            if let Some(warning) =
                in_progress_warning_from_item(&planned.result)
            {
                warnings.push(warning);
            }
            let refs = std::mem::take(&mut planned.pomodoro_refs);
            let day_steps = planner.take_day_steps();
            match planner.loaded_texts(&day_file) {
                Some((original, current)) => {
                    let pre = pre_day.unwrap_or(original);
                    block_tracker
                        .track_item_steps(&pre, &day_steps, &current, refs);
                }
                None => {
                    debug_assert!(
                        refs.is_empty(),
                        "pomodoro block refs without a loaded day file"
                    );
                }
            }
            let task_refs = std::mem::take(&mut planned.task_block_refs);
            // Project moves remove tracked roots from their source: remap
            // before ordinary forwarding so moved and carried blocks follow
            // to the destination instead of tripping the lost-headline guard.
            // Transfer moves relocate tracked note-pull picks the same way.
            let move_landings =
                std::mem::take(&mut planned.project_move_landings);
            for landing in &move_landings {
                if let Some(old_block_id) = landing.old_block_id.as_deref() {
                    planner.remap_created_task(
                        &landing.source,
                        old_block_id,
                        &landing.dest,
                        landing.new_block_id.as_deref(),
                    );
                }
            }
            all_project_moves.extend(move_landings.iter().cloned());
            task_tracker.remap_project_moves(&planner, &move_landings);
            task_tracker.remap_transfer_moves(
                &request.bob_dir,
                &planned.result.transfer_move_output.moves,
                &task_refs,
            );
            task_tracker.track_item(&planner, &pre_tasks, task_refs);
            task_tracker.track_merge_origins(
                &request.bob_dir,
                &planned.result.relation_merge_output.merge_line_origins,
            );
            task_tracker.mark_transfer_move_origins(
                &request.bob_dir,
                &planned.result.transfer_move_output.moves,
            );
            section_tracker.track_item(&planned.result, &request.bob_dir);
            keep_moving_trace.record(
                items.len(),
                &planned,
                &planner,
                &day_file,
            );
            planned.result.gmail = gmail_previews[items.len()].clone();
            items.push(planned);
            draft_item_at.insert(draft_position, items.len() - 1);
            settle_latest_idless_offer_ordinals(
                &mut items,
                &mut planner,
                &request.bob_dir,
                &tasks_plugin_settings,
            );
            track_item_clip_lines(&mut clip_lines, &planner, &items);
            dedupe_fanout_group_warnings(
                &mut warnings,
                warning_start,
                group_key,
                &mut fanout_warning_messages,
            );
        }
        item_start = group_end;
    }

    if let Some(expected) = expect_list.as_ref()
        && expect_index < expected.len()
    {
        if let Some((raw, actual)) = last_expect_guard {
            return Err(CaptureError::past_windows_changed(
                expect_guard_message(&raw, &actual),
            ));
        }
        return Err(CaptureError::past_windows_changed(
            "your timeline changed since the preview".to_string(),
        ));
    }

    // Pass 2: write forward draft edges against staged identities,
    // then settle deferred `:id` Pomodoro links through §13.5
    // (`not_linked`, open Ready prerequisites rising to Next).
    let pre_pass2 = task_tracker.snapshot_pre(&planner);
    let day_before_pass2 = planner.peek_text(&day_file);
    planner.begin_item(day_before_pass2.clone());
    let pass2_lines = apply_forward_draft_edges(
        &draft_plan.forward_edges,
        &parsed_items,
        &draft_identities,
        &draft_item_at,
        &mut items,
        &mut planner,
        &mut dependency_ctx,
        request,
        now,
        &day_file,
        &mut warnings,
        &mut preview_marks,
    )?;
    let pass2_day_steps = planner.take_day_steps();
    settle_deferred_pomodoro_links(
        &draft_plan.forward_blocked,
        &parsed_items,
        &draft_identities,
        &draft_item_at,
        &mut items,
        &mut planner,
        &mut dependency_ctx,
        &request.bob_dir,
    )?;
    settle_held_links(
        &held_projects,
        &mut items,
        &dependency_ctx,
        &mut planner,
        &request.bob_dir,
    )?;
    let (mut pass2_task_refs, pass2_merge_origins) =
        pass2_lines.settle(&planner);
    for item in &mut items {
        pass2_task_refs.append(&mut item.task_block_refs);
        debug_assert!(
            item.pomodoro_refs.is_empty(),
            "a forward reference must end its day step"
        );
    }
    let pass2_task_refs = relocate_task_block_refs(
        &dependency_ctx,
        &mut planner,
        &request.bob_dir,
        pass2_task_refs,
    )?;
    task_tracker.track_item(&planner, &pre_pass2, pass2_task_refs);
    task_tracker.track_merge_origins(&request.bob_dir, &pass2_merge_origins);
    if let Some((original, current)) = planner.loaded_texts(&day_file) {
        let before = day_before_pass2.unwrap_or(original);
        if before != current {
            block_tracker.track_item_steps(
                &before,
                &pass2_day_steps,
                &current,
                Vec::new(),
            );
        }
    }

    // Net successor reporting (SL20): drop linked rows whose bullet or
    // open status a later item took back, before blocks resolve reasons.
    apply_successor_net_post_pass(
        &mut items,
        &mut planner,
        &dependency_ctx,
        &request.bob_dir,
        &keep_moving_trace,
        &all_project_moves,
    );
    // Offer verdicts can insert Cancel Log children and the recovery
    // cascade can rewrite other tracked task lines. Forward task-block
    // references through the whole post-pass before final extraction,
    // especially for ID-less dependents that cannot fall back to a block
    // ID when an insertion shifts their line.
    let pre_offer_post_pass_tasks = task_tracker.snapshot_pre(&planner);
    // Card verdicts apply here: on the staged snapshot right after the
    // successor net post-pass and before inbox-route detection, so the
    // closed rows read as ordinary status changes downstream. The single
    // `write_staged_files` commit still guards external edits.
    // A probe includes rows released by close-after. They only become
    // eligible for a verdict once that recovery has run on this plan.
    let (immediate, deferred): (Vec<_>, Vec<_>) =
        request.offer_verdicts.iter().cloned().partition(|verdict| {
            dependency_ctx.relations().close_after_labels.is_empty()
                || super::offer_verdicts::find_offer_row(&items, &verdict.key)
                    .is_some()
        });
    // Capture marks on unblocked, still-blocked, relation-held, and offered
    // rows before immediate `-x`/`-X` offer verdicts mutate any offered task.
    preview_marks.mark_offer_and_unblocked_rows(&mut items, &planner);
    let mut offer_closes = super::offer_verdicts::plan_offer_verdict_post_pass(
        &immediate,
        &mut items,
        &mut planner,
        &request.bob_dir,
        &dependency_ctx,
        today,
        &day_file,
        Path::new(&day_relative),
        request.dry_run,
    )?;
    task_tracker
        .track_successor_post_pass(&planner, &pre_offer_post_pass_tasks);
    // Requirement carry/drop writes and pull-in links run on the same
    // staged snapshot, after offer verdicts and before inbox-route
    // detection. Probe plans keep `req_selection = None` so this pass
    // collects owners without writing.
    let day_before_req = planner.peek_text(&day_file);
    let (req_owners, req_write_plan, req_jump) =
        super::req_choice::plan_req_post_pass(
            &mut planner,
            request,
            &items,
            &dependency_ctx,
            now,
            &day_file,
            &day_relative,
        )?;
    // Carry-pulled links insert under today's open Pomodoro after item
    // refs were recorded. Forward tracked headlines through that rewrite
    // so `finish_with_successor_reasons` still finds each entry.
    let day_after_req = planner.peek_text(&day_file);
    if let (Some(pre), Some(post)) =
        (day_before_req.as_deref(), day_after_req.as_deref())
        && pre != post
    {
        block_tracker.track_item(Some(pre), Some(post), Vec::new());
    }
    // Move-choice report was precomputed before item planning (with mint
    // and splice); reuse it before pull-in and inbox-route refusals.
    let mut move_choice = move_choice_report;
    let final_draft = expanded_text.as_deref().unwrap_or(&request.raw_text);
    let find_tagged =
        |planner: &CaptureBatchPlanner, dependency_ctx: &DependencyContext| {
            super::agent_links::tagged_tasks(
                planner,
                &request.bob_dir,
                final_draft,
                tags_agent,
                &req_write_plan,
                dependency_ctx,
            )
        };
    let mut tagged = find_tagged(&planner, &dependency_ctx);
    let mut inbox_route = detect_inbox_routes(
        &planner,
        &request.bob_dir,
        &task_settings,
        &dependency_ctx,
        &mut tagged,
    )?;
    let agent_needs = super::agent_needs::find_agent_needs(
        &tagged,
        &super::agent_needs::NeedsDraft {
            text: &request.raw_text,
            forced_route: request.forced_route.as_deref(),
            has_section: request.forced_section.is_some(),
            is_template: template.is_some(),
            is_dry_run: request.dry_run,
            items: &items,
            item_at: &draft_item_at,
            parse: &|text, route| {
                parse_capture_draft_with_options(
                    text,
                    route,
                    request.forced_section.as_deref(),
                    &options,
                )
                .ok()
                .map(|draft| draft.items)
            },
        },
        || {
            new_tasks(
                &draft_identities,
                &draft_item_at,
                &planner,
                &request.bob_dir,
            )
        },
        &planner,
        &request.bob_dir,
        &dependency_ctx,
    );
    let verdict_row_identities =
        super::offer_verdicts::verdict_row_identities(&items);
    super::offer_verdicts::check_inbox_route_verdict_conflict(
        &inbox_route,
        &request.inbox_routes,
        &verdict_row_identities,
    )?;
    super::offer_verdicts::drop_verdict_rows_from_inbox_route(
        &mut inbox_route,
        &verdict_row_identities,
    );
    // Answered route moves run here: after every item, the successor
    // net post-pass, and candidate detection, but before the block
    // trackers finish and the staged files freeze.
    let applied = apply_inbox_routes(
        &mut planner,
        &request.bob_dir,
        &task_settings,
        today,
        inbox_route,
        &request.inbox_routes,
    )?;
    task_tracker.remap_routed_tasks(&applied.moves);
    plan_mention_mirrors(
        &mut dependency_ctx,
        &mut planner,
        &request.bob_dir,
        &mut items,
        &mut warnings,
    )?;
    if !applied.moves.is_empty() {
        tagged = find_tagged(&planner, &dependency_ctx);
    }
    // Every task is in its final note now, so its type and its link are
    // too. The day tracker and the reported lines follow the insertions.
    let pre_agent_links = task_tracker.snapshot_pre(&planner);
    let day_before_links = planner.peek_text(&day_file);
    let mut agent_links = super::agent_links::link_tagged_tasks(
        &mut planner,
        &request.bob_dir,
        tagged,
        &applied.moves,
        &dependency_ctx,
        &mut task_theme_context,
        &day_file,
        now,
        &mut items,
        &mut warnings,
    );
    let mut day_shift = BTreeMap::new();
    if agent_links.changed_day()
        && let Some((original, current)) = planner.loaded_texts(&day_file)
    {
        task_tracker.track_item(&planner, &pre_agent_links, Vec::new());
        let before = day_before_links.unwrap_or(original);
        block_tracker.track_item(Some(&before), Some(&current), Vec::new());
        let before: Vec<&str> = before.lines().collect();
        let current: Vec<&str> = current.lines().collect();
        day_shift = line_maps(&before, &current).0;
    }
    let mut type_agreement = apply_type_agreement(
        &mut planner,
        &request.bob_dir,
        &day_file,
        Path::new(&day_relative),
        today,
    );
    if !type_agreement.is_empty() {
        super::agent_links::follow_renames(
            &mut agent_links,
            &planner,
            &request.bob_dir,
            &day_file,
            &dependency_ctx,
        );
    }
    let mut applied = applied;
    clip_lines.catch_up(&planner);
    settle_capture_notes(
        &mut planner,
        &request.bob_dir,
        &mut block_tracker,
        &mut task_tracker,
        &mut clip_lines,
        &mut items,
        &mut applied,
        &mut offer_closes,
        &mut type_agreement,
        &mut move_choice,
        &day_shift,
    )?;
    // Settle remapped clip marks through its exact line maps.
    clip_lines.resync(&planner);
    super::snooze::refresh_results(
        &mut items,
        &mut planner,
        &request.bob_dir,
        &dependency_ctx,
    )?;
    let task_lineage = planner.task_lineage(final_draft);
    let close_after = super::close_after::finish_batch(
        request,
        &mut planner,
        &dependency_ctx,
        &task_lineage,
        &mut items,
        &deferred,
    )?;
    if close_after
        .as_ref()
        .is_some_and(|report| !report.closed.is_empty())
    {
        // Offer verdicts can themselves release a waiting task, after
        // the first pass. Filter the final rows before numbering them.
        apply_successor_net_post_pass(
            &mut items,
            &mut planner,
            &dependency_ctx,
            &request.bob_dir,
            &keep_moving_trace,
            &all_project_moves,
        );
        // Mark any offer rows newly released by `close_after` before
        // deferred verdicts run; already-verdicted rows keep pre-verdict marks.
        preview_marks.mark_offer_and_unblocked_rows(&mut items, &planner);
    }
    if !deferred.is_empty() {
        let before = task_tracker.snapshot_pre(&planner);
        offer_closes.extend(
            super::offer_verdicts::plan_offer_verdict_post_pass(
                &deferred,
                &mut items,
                &mut planner,
                &request.bob_dir,
                &dependency_ctx,
                today,
                &day_file,
                Path::new(&day_relative),
                request.dry_run,
            )?,
        );
        task_tracker.track_successor_post_pass(&planner, &before);
        offer_closes.sort_by_key(|row| {
            request
                .offer_verdicts
                .iter()
                .position(|verdict| verdict.key == row.key)
        });
    }
    super::relations_dependents::finalize_relation_lines(
        &planner,
        &request.bob_dir,
        &dependency_ctx,
        &mut items,
    );
    let final_day = planner.peek_text(&day_file);
    let successor_reasons = surviving_successor_link_reasons(&items);
    clip_lines.catch_up(&planner);
    let mut pomodoro_blocks = block_tracker.finish_with_successor_reasons(
        final_day.as_deref(),
        &successor_reasons,
        clip_lines.marks_for(&day_file),
    );
    let mut staged_todos = StagedTodos::default();
    let task_blocks = task_tracker.finish(
        &planner,
        &clip_lines,
        &mut staged_todos,
        &mut preview_marks,
    );
    let section_blocks = section_tracker.finish(&planner, &clip_lines);
    // The BLOCKS kill-switch warning surfaces once per batch, and only
    // when a dependency write consulted the switch (§14.10). Plain
    // captures never touch the config and never warn.
    if let Some(warning) = dependency_ctx.blocks_lines_warning()
        && !warnings
            .iter()
            .any(|known| known.as_text() == Some(warning.as_str()))
    {
        warnings.push(warning.into());
    }
    if let Some(warning) = dependency_ctx.linked_from_lines_warning()
        && !warnings
            .iter()
            .any(|known| known.as_text() == Some(warning.as_str()))
    {
        warnings.push(warning.into());
    }
    if let Some(warning) = dependency_ctx.linked_from_mentions_warning()
        && !warnings
            .iter()
            .any(|known| known.as_text() == Some(warning.as_str()))
    {
        warnings.push(warning.into());
    }
    // The close-label policy warning (§17 CL2 / §18 CP2) surfaces once
    // per batch, and only when a relation gesture consulted the policy.
    // Plain captures never touch the config and never warn.
    if let Some(warning) = dependency_ctx.cancel_labels_warning()
        && !warnings
            .iter()
            .any(|known| known.as_text() == Some(warning.as_str()))
    {
        warnings.push(warning.into());
    }
    super::notebook_create::refresh_create_markdown(
        &mut items,
        &planner,
        &request.bob_dir,
    );
    super::record_note::refuse_stranded_beats(
        request,
        &mut planner,
        &mut record_context,
    )?;
    let walk_files = super::record_note::stage_record_walks(
        request,
        &mut planner,
        &mut record_context,
        &mut warnings,
    )?;
    super::record_note::refresh_record_markdown(
        &mut items,
        &planner,
        &request.bob_dir,
    );
    let agent = record_context.signed_agent().cloned();
    #[cfg(test)]
    let (record_folders, record_files_opened) = record_context.catalog_stats();
    // Derive the final album report from the planner's original/current
    // bytes: one entry per actually changed album, with the original disk
    // preimage, final postimage, and original missing/stale state.
    // Net-zero entries are dropped but keep their read guard so a
    // concurrent album change still refuses while record bodies change.
    let raw_edits = record_context.take_album_edits();
    let mut first_state: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for edit in &raw_edits {
        let key = edit.relative.display().to_string().replace('\\', "/");
        if !first_state.contains_key(&key) {
            first_state.insert(key.clone(), edit.state.as_str().to_owned());
            order.push(key);
        }
    }
    let mut album_files: Vec<AlbumFileJson> = Vec::new();
    for key in order {
        let relative = std::path::PathBuf::from(&key);
        let absolute = request.bob_dir.join(&relative);
        if let Some((original, current)) = planner.loaded_texts(&absolute) {
            if original == current {
                planner.guard_merge_read(&absolute, None);
                continue;
            }
            let state = first_state.remove(&key).unwrap_or_else(|| {
                raw_edits
                    .iter()
                    .find(|edit| {
                        edit.relative.display().to_string().replace('\\', "/")
                            == key
                    })
                    .map(|edit| edit.state.as_str().to_owned())
                    .unwrap_or_else(|| "stale".to_owned())
            });
            album_files.push(AlbumFileJson {
                path: key,
                state,
                before: original,
                after: current,
            });
        } else if let Some(edit) = raw_edits.iter().find(|edit| {
            edit.relative.display().to_string().replace('\\', "/") == key
        }) {
            album_files.push(AlbumFileJson {
                path: key,
                state: edit.state.as_str().to_owned(),
                before: edit.before.clone(),
                after: edit.after.clone(),
            });
        }
    }
    album_files.sort_by(|left, right| left.path.cmp(&right.path));
    let mail_close = detect_mail_close(&planner, request, &task_settings);
    super::relations_dependents::finalize_dependent_move_edges(
        &mut planner,
        &request.bob_dir,
        &task_settings,
    )?;
    refresh_settled_created_task_previews(
        &mut planner,
        &request.bob_dir,
        &dependency_ctx,
        &draft_identities,
        &draft_item_at,
        &mut items,
    );
    refresh_existing_owner_cards(
        &mut planner,
        &request.bob_dir,
        &dependency_ctx,
        &draft_plan.forward_edges,
        &draft_identities,
        &draft_item_at,
        &mut items,
    );
    refresh_project_links(
        &mut items,
        &dependency_ctx,
        &planner,
        &request.bob_dir,
    );
    preview_marks.mark_project_links(&mut items, &planner);
    super::dependencies::finalize_dependency_previews(
        &mut planner,
        &request.bob_dir,
        &dependency_ctx,
        &mut items,
    );
    describe_relation_updates(&label_facts, &mut items);
    let drafted = drafted_tasks(
        &may_be_held,
        &draft_identities,
        &draft_item_at,
        &items,
        &applied.moves,
        &planner,
        &request.bob_dir,
    );
    let judged = super::agent_waits::judge(
        &dependency_ctx,
        &planner,
        &request.bob_dir,
        &mut items,
        &drafted,
    );
    let held_instead =
        (!may_be_held.is_empty() && judged != held).then_some(judged);
    warnings.extend(label_warnings);
    // Last, so every move, repair, and settle above has already landed.
    warnings.extend(super::unresolved_links::unresolved_block_link_warnings(
        &dependency_ctx,
        &planner,
        &request.bob_dir,
        expanded_text.as_deref().unwrap_or(&request.raw_text),
        &applied.moves,
        || {
            draft_identities
                .values()
                .filter(|task| !task.existing)
                .map(|task| (task.home.clone(), task.block_id.clone()))
                .collect()
        },
    ));
    let new_tasks = new_tasks(
        &draft_identities,
        &draft_item_at,
        &planner,
        &request.bob_dir,
    );
    staged_todos.mark_new_tasks(
        &new_tasks,
        &mut items,
        &task_blocks,
        &planner,
        &request.bob_dir,
        &task_settings,
    );
    preview_marks.mark_new_tasks(
        &new_tasks,
        &mut items,
        &task_blocks,
        &planner,
        &staged_todos,
    );
    preview_marks.mark_pomodoro_blocks(
        &mut pomodoro_blocks,
        final_day.as_deref(),
        &day_file,
        today,
        &planner,
    );
    questions.locate(&items);
    refuse_repeated_row_ids(&planner, &request.bob_dir, &row_claims)?;
    if items.iter().any(|item| !item.clip_plans.is_empty()) {
        refuse_repeated_pasted_ids(&planner, &request.bob_dir)?;
    }
    Ok(PlannedCaptureBatch {
        held_instead,
        clip_sha256: clip_snapshot.digest(),
        items,
        task_lineage,
        close_after,
        read_guards: std::mem::take(&mut planner.read_guards),
        questions,
        #[cfg(test)]
        note_opens: std::mem::take(&mut planner.note_opens),
        text_files: planner.into_staged_files()?,
        #[cfg(test)]
        record_folders,
        #[cfg(test)]
        record_files_opened,
        album_files,
        walk_files,
        global_destination,
        offer_closes,
        warnings,
        plan_budget: None,
        pomodoro_blocks,
        task_blocks,
        section_blocks,
        move_choice,
        inbox_route: applied.report,
        routed_landings: applied.moves,
        template,
        template_rows,
        type_agreement,
        staged_jobs,
        #[cfg(test)]
        catalog_walks: dependency_ctx.catalog_walk_count(),
        #[cfg(test)]
        snapshot_read_counts: dependency_ctx.snapshot_read_counts(),
        #[cfg(test)]
        graph_builds: dependency_ctx.graph_build_count(),
        #[cfg(test)]
        graph_scan_counts: dependency_ctx.graph_scan_counts(),
        #[cfg(test)]
        todo_reads: staged_todos.reads,
        #[cfg(test)]
        mark_stats: preview_marks.stats(),
        req_owners,
        req_write_plan,
        req_jump,
        req_aware: super::req_choice::is_req_aware(request),
        req_outcomes: Vec::new(),
        mail_close,
        agent_needs,
        agent_links,
        agent,
    })
}

/// Where one draft task is staged.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DraftIdentity {
    /// Vault-relative note.
    home: PathBuf,
    block_id: String,
    /// The item selects a task instead of creating one. Edges may start or
    /// end there, but nothing reports it as part of this capture.
    existing: bool,
}

/// Every task a draft reference can name, once staged. Ordered, so a task
/// two occurrences name always reports its creator.
type DraftIdentities = BTreeMap<DraftOccurrence, DraftIdentity>;

/// The block ID of the existing task an item selects (`@route+id`,
/// `@route:id`, `^route:id`), or `None` when it creates its own task.
pub(super) fn selected_existing_task(
    parsed: &capture_language::ParsedCaptureText,
) -> Option<&str> {
    match &parsed.kind {
        CaptureKind::TaskToggle { block_id, .. }
        | CaptureKind::PomodoroLink { block_id, .. }
        | CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId(block_id),
            ..
        } => Some(block_id),
        CaptureKind::Pomodoro {
            block_id,
            start: None,
            close: None,
            ..
        } if parsed.body.trim().is_empty() => Some(block_id),
        _ => None,
    }
}

/// One resolved draft edge: the owning task, its raw text, the sigil
/// kind, and the target task.
#[derive(Clone)]
struct DraftEdge {
    raw: String,
    owner: DraftOccurrence,
    kind: DraftEdgeKind,
    target: DraftOccurrence,
}

impl DraftEdge {
    /// Whether Pass 2 writes the edge. An item stages all of its tasks
    /// before it writes any edge, so only a later item is out of reach.
    fn is_forward(&self) -> bool {
        self.target.item > self.owner.item
    }
}

#[derive(Clone)]
enum DraftEdgeKind {
    Ampersand,
    Star,
    /// The relation as typed; its target is the edge's.
    Relation(Box<ParsedRelation>),
}

/// What Pass 1 and Pass 2 need from the lexical draft-local pre-pass:
/// the target table for rewriting backward edges, the tasks an edge must
/// name and so must have an ID at birth, the explicit IDs to reserve
/// before any mint runs, forward-blocked dependents, and the forward
/// edges Pass 2 writes once both endpoints exist.
struct DraftExecutionPlan {
    table: capture_language::draft_refs::DraftTargetTable,
    addressed: BTreeSet<DraftOccurrence>,
    explicit_reserves: Vec<(PathBuf, String)>,
    forward_blocked: BTreeSet<DraftOccurrence>,
    /// Every `*` of the draft: the item that typed it, and the task that
    /// waits because of it.
    stars: Vec<(usize, DraftOccurrence)>,
    forward_edges: Vec<DraftEdge>,
}

/// Draft-local pre-pass (grammar 53): resolve every `&-` / `&^id`
/// (and `*` / `~` / `~~` form) against the `DraftTargetTable`, refuse
/// invalid refs with their diagnostics, refuse cycles, then classify
/// forward-blocked dependents and forward edges for Pass 2. Backward
/// refs resolve to staged identities in Pass 1; forward refs wait for
/// Pass 2. Runs on the expanded items before anything stages, so
/// `bob capture` and `--dry-run` refuse without touching the vault.
fn draft_local_pre_pass(
    bob_dir: &Path,
    items: &[capture_language::ParsedCaptureItem],
) -> Result<DraftExecutionPlan, CaptureError> {
    use capture_language::draft_refs::{
        DraftItemTarget, DraftRefUse, DraftTargetTable,
    };
    // Standalone trailing `^id` naming already ran at parse time
    // (`draft.rs`, before `@@` inheritance), so their anchors resolve
    // like every other explicit ID here.
    let targets: Vec<DraftItemTarget> = items
        .iter()
        .enumerate()
        .map(|(position, item)| execution_draft_target(position, item))
        .collect();
    let table = DraftTargetTable::build(targets);
    // A duplicate ID between ordinary tasks stays on the established
    // execution path (item/line `block ID ... already exists` refusals). One
    // that involves a new project refuses here, with the code and sentence
    // `capture-parse` reports and the exit status that path always had.
    if let Some(duplicate) = table.project_duplicate() {
        return Err(CaptureError::io_code(
            duplicate.message.clone(),
            duplicate.code,
        ));
    }
    let modifiers = execution_draft_modifiers(items);
    let uses: Vec<DraftRefUse<'_>> =
        modifiers.iter().map(|modifier| modifier.used).collect();
    let found = table.resolve_all(&uses);
    if let Some(refusal) = found.refusals.first() {
        let mut message = refusal.message.clone();
        if refusal.code == "local_ref_unknown"
            && let Some(hint) = modifiers
                .iter()
                .zip(&found.resolved)
                .find(|(_, resolved)| resolved.is_none())
                .and_then(|(modifier, _)| {
                    unknown_vault_hint(bob_dir, items, modifier.used)
                })
        {
            message.push_str(&hint);
        }
        return Err(CaptureError::usage_code(message, refusal.code));
    }
    if let Some(cycle) = found.cycle {
        return Err(CaptureError::usage_code(cycle.message, cycle.code));
    }
    let mut draft_edges: Vec<DraftEdge> = Vec::new();
    for (modifier, resolved) in modifiers.iter().zip(found.resolved) {
        let Some(resolved) = resolved else {
            continue;
        };
        let owner = modifier.used.owner;
        draft_edges.push(DraftEdge {
            raw: modifier.raw.to_string(),
            owner,
            kind: match modifier.typed {
                TypedModifier::WaitsOn => DraftEdgeKind::Ampersand,
                TypedModifier::Blocks => DraftEdgeKind::Star,
                TypedModifier::Relation(relation) => {
                    DraftEdgeKind::Relation(Box::new(relation.clone()))
                }
            },
            target: resolved.target,
        });
    }
    // The project's note is staged before its rows' edges are written, so
    // a row that owns one, a vault locator included, is named by its ID.
    let mut addressed: BTreeSet<DraftOccurrence> = BTreeSet::new();
    for (index, item) in items.iter().enumerate() {
        for (row, bullet) in item.parsed.sub_bullets.iter().enumerate() {
            if bullet
                .relationships
                .as_deref()
                .is_some_and(|owned| !owned.is_empty())
            {
                addressed.insert(DraftOccurrence::row(index, row));
            }
        }
    }
    // A task is forward-blocked when it is the dependent of an edge
    // written after the task itself was staged: a forward `&`, a later
    // `*` targeting it, or an earlier forward `*` targeting it. Waiting on
    // a project row typed as done blocks nothing.
    let mut forward_blocked: BTreeSet<DraftOccurrence> = BTreeSet::new();
    let mut stars: Vec<(usize, DraftOccurrence)> = Vec::new();
    let settings =
        std::cell::LazyCell::new(|| note_tasks::read_settings(bob_dir));
    let born_open = |task: DraftOccurrence| {
        task.sub_bullet.is_none_or(|row| {
            row_born_open(&items[task.item].parsed.sub_bullets[row], &settings)
        })
    };
    let mut forward_edges: Vec<DraftEdge> = Vec::new();
    for edge in &draft_edges {
        addressed.insert(edge.target);
        if edge.is_forward() {
            // The owner of a forward edge is staged before the target
            // exists; mint its ID so Pass 2 can name it.
            addressed.insert(edge.owner);
            forward_edges.push(edge.clone());
        }
        match edge.kind {
            DraftEdgeKind::Star => {
                stars.push((edge.owner.item, edge.target));
                forward_blocked.insert(edge.target);
            }
            DraftEdgeKind::Ampersand
                if edge.is_forward() && born_open(edge.target) =>
            {
                forward_blocked.insert(edge.owner);
            }
            DraftEdgeKind::Ampersand | DraftEdgeKind::Relation(_) => {}
        }
    }
    // Reserve every explicit draft ID on its destination note before
    // any mint runs, so an earlier minted ID can never take a later
    // item's authored `^id`. A project's slug names the note, not a task
    // in it, so it reserves nothing; its rows' IDs do.
    let mut explicit_reserves: Vec<(PathBuf, String)> = Vec::new();
    for (position, item) in items.iter().enumerate() {
        let target = execution_draft_target(position, item);
        if let Some(project) = target.project
            && let Some(note) = project.note
        {
            let note = PathBuf::from(format!("{note}.md"));
            explicit_reserves.extend(
                project
                    .rows
                    .into_iter()
                    .filter_map(|row| Some((note.clone(), row.explicit_id?))),
            );
        }
        match (target.route, target.explicit_id) {
            (Some(route), Some(id)) => {
                explicit_reserves.push((relative_target(Some(&route)), id));
            }
            (_, Some(id)) => {
                explicit_reserves.push((relative_target(None), id));
            }
            _ => {}
        }
    }
    Ok(DraftExecutionPlan {
        table,
        addressed,
        explicit_reserves,
        forward_blocked,
        stars,
        forward_edges,
    })
}

/// Refuse a draft that would end a requirement or nested note in an ID its
/// note or the draft already uses. Runs before anything stages.
fn refuse_taken_row_ids(
    bob_dir: &Path,
    claims: &[capture_language::row_ids::DraftIdClaim],
) -> Result<(), CaptureError> {
    use capture_language::row_ids;
    let clashes = row_ids::find_clashes(claims, |notes| {
        notes
            .iter()
            .filter_map(|note| {
                let path = bob_dir.join(relative_target(Some(note)));
                let contents = fs::read_to_string(path).ok()?;
                let partner = crate::native::idea_notes::partner_on_disk(
                    bob_dir,
                    &relative_target(Some(note)),
                    &contents,
                );
                let in_use =
                    BlockIdsInUse::in_note(&contents).with_partner(partner);
                Some((note.to_string(), in_use))
            })
            .collect()
    });
    row_ids::clashes_message(&clashes).map_or(Ok(()), |message| {
        Err(CaptureError::usage_code(message, row_ids::BLOCK_ID_IN_USE))
    })
}

/// Refuse a plan that ends two rows of one note in the ID a draft row asked
/// for. The names were free before planning, so this only meets a row that
/// arrived with one: a moved subtree, or a clipboard line.
fn refuse_repeated_row_ids(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    claims: &[capture_language::row_ids::DraftIdClaim],
) -> Result<(), CaptureError> {
    use capture_language::row_ids::{self, ClaimedLine};
    let mut finished: HashMap<&str, BlockIdsInUse> = HashMap::new();
    for claim in claims {
        let ClaimedLine::Row { owner } = &claim.names else {
            continue;
        };
        let note = claim.note.as_str();
        if !finished.contains_key(note) {
            let path = bob_dir.join(relative_target(Some(note)));
            let Some(text) = planner.staged_text(&path) else {
                continue;
            };
            finished.insert(note, planner.ids_in_use(bob_dir, &path, text));
        }
        let in_note = &finished[note];
        if let Some(partner) = in_note.shared_with_partner(&claim.id) {
            let free = row_ids::free_name(&claim.id, owner.as_deref(), in_note);
            return Err(CaptureError::usage_code(
                format!(
                    "this capture would leave ^{} in both {note} and {}; try \
                     ^{free}",
                    claim.id,
                    crate::native::idea_notes::route_of(partner)
                ),
                row_ids::BLOCK_ID_IN_USE,
            ));
        }
        if let [_, _, ..] = in_note.rows(&claim.id) {
            let free = row_ids::free_name(&claim.id, owner.as_deref(), in_note);
            return Err(CaptureError::usage_code(
                format!(
                    "this capture also brings a line ending in ^{} into \
                     {note}; try ^{free}",
                    claim.id
                ),
                row_ids::BLOCK_ID_IN_USE,
            ));
        }
    }
    Ok(())
}

/// Refuse a paste that leaves two rows of one note, or of the two notes of a
/// pair, with the same ID. The draft does not hold the copied text, so no
/// earlier check has seen it.
fn refuse_repeated_pasted_ids(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
) -> Result<(), CaptureError> {
    use capture_language::row_ids::BLOCK_ID_IN_USE;
    for (path, before, after) in planner.note_changes() {
        let in_note = planner.ids_in_use(bob_dir, path, after);
        let before = BlockIdsInUse::in_note(before);
        let stem = |path: &Path| {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        if let Some((row, partner)) = in_note.newly_shared_since(&before) {
            return Err(CaptureError::usage_code(
                format!(
                    "this capture would end a line of {} in ^{}, which {} \
                     already uses; take it off the copied text",
                    stem(path),
                    row.id,
                    stem(partner)
                ),
                BLOCK_ID_IN_USE,
            ));
        }
        if let Some(row) = in_note.repeated_since(&before) {
            let note = stem(path);
            return Err(CaptureError::usage_code(
                format!(
                    "this capture would end two lines of {note} in ^{}; take \
                     it off the copied text",
                    row.id
                ),
                BLOCK_ID_IN_USE,
            ));
        }
    }
    Ok(())
}

/// One draft-local modifier of the parsed draft.
struct DraftModifier<'a> {
    used: capture_language::draft_refs::DraftRefUse<'a>,
    raw: &'a str,
    typed: TypedModifier<'a>,
}

/// The family a draft-local modifier belongs to, with the parsed relation
/// behind a `~` / `~~`.
#[derive(Clone, Copy)]
enum TypedModifier<'a> {
    WaitsOn,
    Blocks,
    Relation(&'a ParsedRelation),
}

/// Every relation one item types: its own, then its project rows'.
fn typed_relations(
    parsed: &capture_language::ParsedCaptureText,
) -> impl Iterator<Item = &ParsedRelation> {
    let rows = parsed
        .sub_bullets
        .iter()
        .filter_map(|row| row.relationships.as_deref())
        .flat_map(|owned| &owned.relations);
    parsed.relations.iter().chain(rows)
}

/// Every draft-local modifier, grouped by the task that owns it: each
/// item's own first, then its project rows' in order. A task's `&`, `*`,
/// and relation modifiers keep that family order.
fn execution_draft_modifiers(
    items: &[capture_language::ParsedCaptureItem],
) -> Vec<DraftModifier<'_>> {
    use capture_language::draft_refs::DraftRefUse;
    let mut modifiers = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let parsed = &item.parsed;
        let rows = parsed.sub_bullets.iter().enumerate().filter_map(
            |(sub_bullet, row)| {
                let owned = row.relationships.as_deref()?;
                Some((
                    DraftOccurrence::row(index, sub_bullet),
                    &owned.dependencies,
                    &owned.blocked_tasks,
                    &owned.relations,
                ))
            },
        );
        let own = (
            DraftOccurrence::item(index),
            &parsed.dependencies,
            &parsed.blocked_tasks,
            &parsed.relations,
        );
        for (owner, waits_on, blocks, relations) in
            std::iter::once(own).chain(rows)
        {
            for (kind, typed, entries) in [
                (DraftRefKind::WaitsOn, TypedModifier::WaitsOn, waits_on),
                (DraftRefKind::Blocks, TypedModifier::Blocks, blocks),
            ] {
                modifiers.extend(entries.iter().filter_map(|entry| {
                    Some(DraftModifier {
                        used: DraftRefUse {
                            owner,
                            kind,
                            draft_ref: entry.draft_ref.as_ref()?,
                            range: entry.span.unwrap_or((item.start, item.end)),
                        },
                        raw: &entry.raw,
                        typed,
                    })
                }));
            }
            modifiers.extend(relations.iter().filter_map(|relation| {
                Some(DraftModifier {
                    used: DraftRefUse {
                        owner,
                        kind: DraftRefKind::Relation(relation.direction),
                        draft_ref: relation.draft_ref.as_ref()?,
                        range: relation.span.unwrap_or((item.start, item.end)),
                    },
                    raw: &relation.raw,
                    typed: TypedModifier::Relation(relation),
                })
            }));
        }
    }
    modifiers
}

/// Mark every prerequisite or related task this capture created in
/// one planned item's JSON summaries: rewritten draft edges report
/// `in_draft` with their draft item, so pickers and previews can name
/// the draft row. A project's rows report the project's item. A `*` also
/// reports whether the task it blocks is new, and a relation reports its
/// related task only, never the task that typed it.
fn mark_draft_identities_in_summaries(
    planned: &mut PlannedCaptureItem,
    identities: &DraftIdentities,
) {
    let mut creators: HashMap<(String, String), DraftOccurrence> =
        HashMap::new();
    for (occurrence, task) in identities {
        if task.existing {
            continue;
        }
        // In draft order, so the first claim is the task's creator.
        creators
            .entry((
                super::dependencies::display_relative(&task.home),
                task.block_id.clone(),
            ))
            .or_insert(*occurrence);
    }
    let mut summaries: Vec<&mut super::output::DependencyUpdateJson> =
        Vec::new();
    if let Some(update) = planned.result.dependency_update.as_mut() {
        summaries.push(update);
    }
    summaries.extend(planned.result.dependency_updates.iter_mut());
    for summary in summaries {
        if summary.role == output::DependencyUpdateRole::BlockedTask
            && let Some(block_id) = &summary.dependent_block_id
            && let Some(creator) = creators
                .get(&(summary.dependent_note.clone(), block_id.clone()))
        {
            summary.dependent_in_draft = true;
            summary.dependent_draft_item = Some(creator.item);
        }
        for prereq in &mut summary.prerequisites {
            if let Some(creator) =
                creators.get(&(prereq.note.clone(), prereq.block_id.clone()))
            {
                prereq.in_draft = true;
                prereq.draft_item = Some(creator.item);
            }
        }
    }
    for update in &mut planned.result.relation_updates {
        let related = match update.direction {
            RelationDirection::To => &update.target,
            RelationDirection::From => &update.source,
        };
        if let Some(creator) =
            creators.get(&(related.path.clone(), related.block_id.clone()))
        {
            update.in_draft = true;
            update.draft_item = Some(creator.item);
        }
    }
}

/// Rewrite one item's backward draft edges to pre-resolved vault
/// locators, so the unchanged writers plan them like typed
/// `&note:id` modifiers. Strip forward edges: Pass 2 writes them
/// after the target has staged.
fn rewrite_pass1_draft_refs(
    table: &capture_language::draft_refs::DraftTargetTable,
    identities: &DraftIdentities,
    position: usize,
    parsed: &mut capture_language::ParsedCaptureText,
) -> Result<(), CaptureError> {
    let owner = DraftOccurrence::item(position);
    for (kind, entries) in [
        (DraftRefKind::WaitsOn, &mut parsed.dependencies),
        (DraftRefKind::Blocks, &mut parsed.blocked_tasks),
    ] {
        let mut kept = Vec::with_capacity(entries.len());
        for entry in entries.drain(..) {
            let Some(target) = resolve_draft_entry(table, owner, &entry, kind)?
            else {
                kept.push(entry);
                continue;
            };
            if target.item > position {
                continue;
            }
            let task = identities
                .get(&target)
                .ok_or_else(|| draft_identity_missing(&entry.raw))?;
            kept.push(proven_dependency(
                &entry.raw,
                &task.home,
                &task.block_id,
            ));
        }
        *entries = kept;
    }
    let mut kept_relations = Vec::new();
    for relation in parsed.relations.drain(..) {
        let Some(draft_ref) = &relation.draft_ref else {
            kept_relations.push(relation);
            continue;
        };
        let target = resolve_draft_target(
            table,
            owner,
            draft_ref,
            DraftRefKind::Relation(relation.direction),
            relation.span,
        )?;
        if target.item > position {
            continue;
        }
        let task = identities
            .get(&target)
            .ok_or_else(|| draft_identity_missing(&relation.raw))?;
        let task = proven_dependency(&relation.raw, &task.home, &task.block_id);
        kept_relations.push(relation_to(&relation, task));
    }
    parsed.relations = kept_relations;
    Ok(())
}

/// The draft task one reference names. The pre-pass already resolved every
/// reference, so an error here only repeats a refusal it raised.
fn resolve_draft_target(
    table: &capture_language::draft_refs::DraftTargetTable,
    owner: DraftOccurrence,
    draft_ref: &capture_language::draft_refs::DraftRef,
    kind: DraftRefKind,
    span: Option<(usize, usize)>,
) -> Result<DraftOccurrence, CaptureError> {
    table
        .resolve(owner, draft_ref, kind.sigil(), span.unwrap_or((0, 0)))
        .map(|resolved| resolved.target)
        .map_err(|diagnostic| {
            CaptureError::usage_code(diagnostic.message, diagnostic.code)
        })
}

/// The draft task one `&` / `*` modifier names, or `None` for a typed
/// vault locator.
fn resolve_draft_entry(
    table: &capture_language::draft_refs::DraftTargetTable,
    owner: DraftOccurrence,
    entry: &capture_language::ParsedDependency,
    kind: DraftRefKind,
) -> Result<Option<DraftOccurrence>, CaptureError> {
    entry
        .draft_ref
        .as_ref()
        .map(|draft_ref| {
            resolve_draft_target(table, owner, draft_ref, kind, entry.span)
        })
        .transpose()
}

/// What the draft asks of one new project's rows: which of them an edge
/// has to name, the edges to write with the project, and the tasks that
/// end up waiting. Edges to later items are Pass 2's.
#[allow(clippy::too_many_arguments)]
fn plan_project_rows(
    draft_plan: &DraftExecutionPlan,
    identities: &DraftIdentities,
    position: usize,
    parsed: &capture_language::ParsedCaptureText,
    later: &[capture_language::ParsedCaptureItem],
    ctx: &DependencyContext,
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
) -> Result<ProjectRowPlan, CaptureError> {
    let mut plan = ProjectRowPlan::default();
    if !matches!(parsed.kind, CaptureKind::ProjectNote { .. }) {
        return Ok(plan);
    }
    plan.addressed.extend(
        draft_plan
            .addressed
            .iter()
            .filter(|occurrence| occurrence.item == position)
            .filter_map(|occurrence| occurrence.sub_bullet),
    );
    for bullet in &parsed.sub_bullets {
        let (Some(row), Some(owned)) =
            (bullet.draft_row, bullet.relationships.as_deref())
        else {
            continue;
        };
        let owner = DraftOccurrence::row(position, row);
        // `None` for a task of a later item: that edge is Pass 2's.
        let endpoint = |entry: &capture_language::ParsedDependency,
                        kind: DraftRefKind|
         -> Result<Option<RowTarget>, CaptureError> {
            let raw = &entry.raw;
            let target =
                resolve_draft_entry(&draft_plan.table, owner, entry, kind)?;
            Ok(match target {
                None => Some(RowTarget::Task(entry.clone())),
                Some(target) if target.item > position => None,
                Some(DraftOccurrence {
                    item,
                    sub_bullet: Some(row),
                }) if item == position => Some(RowTarget::Row {
                    row,
                    raw: raw.clone(),
                }),
                Some(target) => {
                    let task = identities
                        .get(&target)
                        .ok_or_else(|| draft_identity_missing(raw))?;
                    Some(RowTarget::Task(proven_dependency(
                        raw,
                        &task.home,
                        &task.block_id,
                    )))
                }
            })
        };
        let endpoints = |entries: &[capture_language::ParsedDependency],
                         kind: DraftRefKind|
         -> Result<Vec<RowTarget>, CaptureError> {
            entries
                .iter()
                .filter_map(|entry| endpoint(entry, kind).transpose())
                .collect()
        };
        let mut relations = Vec::with_capacity(owned.relations.len());
        for relation in &owned.relations {
            let kind = DraftRefKind::Relation(relation.direction);
            if let Some(target) = endpoint(&related_task(relation), kind)? {
                relations.push(RowRelation {
                    typed: relation.clone(),
                    target,
                });
            }
        }
        let edges = RowEdges {
            row,
            waits_on: endpoints(&owned.dependencies, DraftRefKind::WaitsOn)?,
            blocks: endpoints(&owned.blocked_tasks, DraftRefKind::Blocks)?,
            relations,
        };
        if !edges.is_empty() {
            plan.edges.push(edges);
        }
    }
    let waiting = &draft_plan.forward_blocked;
    let draft = DraftHolds {
        rows: waiting
            .iter()
            .filter(|task| task.item == position)
            .filter_map(|task| task.sub_bullet)
            .collect(),
        project: waiting.contains(&DraftOccurrence::item(position)),
        // An earlier item's `*` is already written. The move's own link
        // may drop it, as a later `@route:id` may.
        starred: draft_plan
            .stars
            .iter()
            .filter(|(owner, _)| *owner >= position)
            .filter_map(|(_, task)| identities.get(task))
            .map(|task| (task.home.clone(), task.block_id.clone()))
            .collect(),
    };
    plan.held = HeldLinks::find(
        ctx,
        planner,
        bob_dir,
        parsed,
        &plan.edges,
        draft,
        later,
    );
    Ok(plan)
}

/// This item may have moved a task that an earlier item of the draft
/// created or selected. The task's identity follows it, so its reports and
/// every edge written from here on still reach it.
fn rebind_moved_draft_identities(
    identities: &mut DraftIdentities,
    bob_dir: &Path,
    project_moves: &[ProjectMoveLanding],
    transfers: &[super::transfer::TransferMoveJson],
) {
    let landings = project_moves
        .iter()
        .map(|landing| {
            (
                landing.source.clone(),
                &landing.old_block_id,
                PathBuf::from(&landing.dest_relative),
                &landing.new_block_id,
            )
        })
        .chain(transfers.iter().map(|movement| {
            (
                bob_dir.join(&movement.source_path),
                &movement.old_block_id,
                PathBuf::from(&movement.destination_path),
                &movement.new_block_id,
            )
        }));
    let landed: HashMap<(PathBuf, &str), (PathBuf, &str)> = landings
        .filter_map(|(source, old_id, dest, new_id)| {
            Some(((source, old_id.as_deref()?), (dest, new_id.as_deref()?)))
        })
        .collect();
    if landed.is_empty() {
        return;
    }
    for task in identities.values_mut() {
        let key = (bob_dir.join(&task.home), task.block_id.as_str());
        if let Some((dest, new_id)) = landed.get(&key) {
            let new_id = new_id.to_string();
            task.home = dest.clone();
            task.block_id = new_id;
        }
    }
}

fn absorb_pass2_dependency_write(
    planned: &mut PlannedCaptureItem,
    update: PlannedDependencyUpdate,
) {
    let mut summaries = if planned.result.dependency_updates.is_empty() {
        planned
            .result
            .dependency_update
            .take()
            .into_iter()
            .collect()
    } else {
        planned.result.dependency_update = None;
        std::mem::take(&mut planned.result.dependency_updates)
    };
    let mut refs = Vec::new();
    let mut pomodoro_refs = std::mem::take(&mut planned.pomodoro_refs);
    let mut blocks_line_updates =
        std::mem::take(&mut planned.result.blocks_line_updates);
    let mut absorbed = std::mem::take(
        &mut planned
            .result
            .transfer_move_output
            .absorbed_plain_link_output
            .absorbed_plain_links,
    );
    let mut linked_from =
        std::mem::take(&mut planned.result.linked_from_line_updates);
    absorb_dependency_write(
        update,
        &mut summaries,
        &mut refs,
        &mut pomodoro_refs,
        &mut blocks_line_updates,
        &mut absorbed,
        &mut linked_from,
    );
    let (singular, array) = fold_dependency_updates(summaries);
    planned.result.dependency_update = singular;
    planned.result.dependency_updates = array;
    planned.task_block_refs.extend(refs);
    planned.pomodoro_refs = pomodoro_refs;
    planned.result.blocks_line_updates = blocks_line_updates;
    planned
        .result
        .transfer_move_output
        .absorbed_plain_link_output
        .absorbed_plain_links = absorbed;
    planned.result.linked_from_line_updates = linked_from;
}

/// Pass 2: write each forward draft edge against the staged endpoints
/// through the existing-task writers. The edges of one task are contiguous
/// and go down in the order its item would have written them: `&`, `*`,
/// then all of its relations with their label effects.
#[allow(clippy::too_many_arguments)]
fn apply_forward_draft_edges(
    edges: &[DraftEdge],
    parsed_items: &[capture_language::ParsedCaptureItem],
    identities: &DraftIdentities,
    draft_item_at: &HashMap<usize, usize>,
    items: &mut [PlannedCaptureItem],
    planner: &mut CaptureBatchPlanner,
    dependency_ctx: &mut DependencyContext,
    request: &CaptureRequest,
    now: chrono::NaiveDateTime,
    day_file: &Path,
    warnings: &mut Vec<CaptureWarning>,
    preview_marks: &mut PreviewMarks,
) -> Result<StagedLines, CaptureError> {
    let mut lines = StagedLines::default();
    for owned in edges.chunk_by(|left, right| left.owner == right.owner) {
        let owner = owned[0].owner;
        let item_idx = draft_item_at
            .get(&owner.item)
            .copied()
            .ok_or_else(|| draft_identity_missing(&owned[0].raw))?;
        let parsed = &parsed_items[owner.item];
        let planned = &mut items[item_idx];
        planner.begin_day_step(day_file);
        write_forward_edges(
            owned,
            &parsed.parsed.kind,
            identities,
            planned,
            planner,
            dependency_ctx,
            request,
            now,
            warnings,
            &mut lines,
            preview_marks,
        )
        .map_err(|mut error| {
            let context = capture_error_context(parsed.index + 1, parsed);
            error.message = format!("{context}: {}", error.message);
            error
        })?;
        planner
            .end_day_step(day_file, std::mem::take(&mut planned.pomodoro_refs));
        mark_draft_identities_in_summaries(planned, identities);
        planned.result.normalize_dependency_updates();
        // What the edges unlinked belongs to the item that owns them.
        let consumed = planner.take_consumed_links();
        planned.result.consumed_links.extend(consumed);
    }
    Ok(lines)
}

/// Write one task's forward edges.
#[allow(clippy::too_many_arguments)]
fn write_forward_edges(
    owned: &[DraftEdge],
    kind: &CaptureKind,
    identities: &DraftIdentities,
    planned: &mut PlannedCaptureItem,
    planner: &mut CaptureBatchPlanner,
    dependency_ctx: &mut DependencyContext,
    request: &CaptureRequest,
    now: chrono::NaiveDateTime,
    warnings: &mut Vec<CaptureWarning>,
    lines: &mut StagedLines,
    preview_marks: &mut PreviewMarks,
) -> Result<(), CaptureError> {
    let bob_dir = request.bob_dir.as_path();
    let endpoint = |occurrence: &DraftOccurrence, raw: &str| {
        identities
            .get(occurrence)
            .ok_or_else(|| draft_identity_missing(raw))
    };
    let typed_by = endpoint(&owned[0].owner, &owned[0].raw)?;
    let owner = DependentRef {
        relative: typed_by.home.clone(),
        block_id: typed_by.block_id.clone(),
    };
    // The same choices a backward edge of this owner makes.
    let (star, owner_kind) = if typed_by.existing {
        (
            ExistingDependencyOptions::star_existing_owner(),
            RelationOwnerKind::Existing,
        )
    } else {
        (
            ExistingDependencyOptions::star_new_blocker(),
            RelationOwnerKind::Staged,
        )
    };
    let mut waits_on = Vec::new();
    let mut blocks = Vec::new();
    let mut relations = Vec::new();
    for edge in owned {
        let named = endpoint(&edge.target, &edge.raw)?;
        let target = proven_dependency(&edge.raw, &named.home, &named.block_id);
        match &edge.kind {
            DraftEdgeKind::Ampersand => {
                let update = plan_existing_task_dependencies(
                    dependency_ctx,
                    planner,
                    bob_dir,
                    now,
                    &owner,
                    std::slice::from_ref(&target),
                    warnings,
                    ExistingDependencyOptions::ampersand(),
                )?;
                absorb_pass2_dependency_write(planned, update);
                waits_on.push(target);
            }
            DraftEdgeKind::Star => {
                let writes = plan_blocked_task_writes(
                    dependency_ctx,
                    planner,
                    bob_dir,
                    now,
                    &owner,
                    std::slice::from_ref(&target),
                    warnings,
                    star,
                )?;
                for write in writes {
                    absorb_pass2_dependency_write(planned, write);
                }
                blocks.push(target);
            }
            DraftEdgeKind::Relation(typed) => {
                relations.push(relation_to(typed, target));
            }
        }
    }
    if relations.is_empty() {
        return Ok(());
    }
    let owner = RelationOwner::from_dependent(
        dependency_ctx,
        planner,
        bob_dir,
        &owner,
    )?;
    let mut reports = plan_item_relations(
        dependency_ctx,
        planner,
        request,
        TypedModifiers {
            kind,
            dependencies: &waits_on,
            blocked_tasks: &blocks,
            relations: &relations,
        },
        &owner,
        owner_kind,
        now,
        warnings,
        preview_marks,
    )?;
    reports.settle_offers(planner, bob_dir);
    reports.hand_over_lines(planner, bob_dir, lines);
    reports.fold_into(planned);
    Ok(())
}

fn is_new_pomodoro_link_item(
    parsed: &capture_language::ParsedCaptureText,
) -> bool {
    matches!(
        parsed.kind,
        CaptureKind::Pomodoro {
            start: None,
            close: None,
            ..
        }
    ) && !parsed.body.trim().is_empty()
}

fn draft_link_matches_identity(
    relative: &Path,
    block_id: &str,
    owner_relative: &Path,
    link: &crate::native::task_dependencies::parse::DependencyLink,
) -> bool {
    if block_id != link.block_id {
        return false;
    }
    if link.target.is_empty() {
        return relative == owner_relative;
    }
    super::dependencies::route_without_extension(relative) == link.target
}

/// After Pass 2, a forward-blocked `:id` item stays unlinked: report
/// `link_guard.not_linked` and raise any remaining Ready prerequisites
/// to Next. Never create a Task Link and never empty a Pomodoro entry.
#[allow(clippy::too_many_arguments)]
fn settle_deferred_pomodoro_links(
    forward_blocked: &BTreeSet<DraftOccurrence>,
    parsed_items: &[capture_language::ParsedCaptureItem],
    identities: &DraftIdentities,
    draft_item_at: &HashMap<usize, usize>,
    items: &mut [PlannedCaptureItem],
    planner: &mut CaptureBatchPlanner,
    dependency_ctx: &mut DependencyContext,
    bob_dir: &Path,
) -> Result<(), CaptureError> {
    if forward_blocked.is_empty() {
        return Ok(());
    }
    // Only an item can be an `@route:id` link; `settle_held_links` takes
    // care of a new project's rows.
    for task in forward_blocked.iter().filter(|task| !task.is_row()) {
        let Some(parsed) = parsed_items.get(task.item) else {
            continue;
        };
        if !is_new_pomodoro_link_item(&parsed.parsed) {
            continue;
        }
        let Some(DraftIdentity {
            home: relative,
            block_id,
            ..
        }) = identities.get(task)
        else {
            continue;
        };
        let Some(&item_idx) = draft_item_at.get(&task.item) else {
            continue;
        };
        let absolute = absolute_note(bob_dir, relative);
        let contents = current_note_text(planner, &absolute)?;
        let scan = note_tasks::scan(&contents, dependency_ctx.settings());
        let label = display_relative(relative);
        let task = lookup_staged_task(&scan, &label, block_id)?;
        let lines: Vec<&str> = contents.lines().collect();
        let fenced = crate::native::task_status_hooks::fenced_lines(
            &lines,
            0..lines.len(),
        );
        let open_links = match crate::native::task_dependencies::parse::dependency_child_of(
            &lines,
            &fenced,
            task.line_index,
        ) {
            Some(child) => match child.parsed {
                crate::native::task_dependencies::parse::DependencyLine::Accepted {
                    links,
                    ..
                } => links
                    .into_iter()
                    .filter(|link| !link.struck)
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        let mut promoted = Vec::new();
        let mut open_labels = Vec::new();
        for link in &open_links {
            let note = if link.target.is_empty() {
                super::dependencies::route_without_extension(relative)
            } else {
                link.target.clone()
            };
            open_labels.push(format!("[[{note}#^{}]]", link.block_id));
            // Only the draft's own tasks rise here. An existing one keeps
            // its lane, as it does for a typed locator.
            let Some(DraftIdentity {
                home: prereq_rel,
                block_id: prereq_id,
                ..
            }) = identities.values().find(|task| {
                !task.existing
                    && draft_link_matches_identity(
                        &task.home,
                        &task.block_id,
                        relative,
                        link,
                    )
            })
            else {
                continue;
            };
            // §13.4: a project's own task is never raised.
            if prereq_id == "prj" {
                continue;
            }
            let prereq_abs = absolute_note(bob_dir, prereq_rel);
            let prereq_contents = current_note_text(planner, &prereq_abs)?;
            let prereq_scan =
                note_tasks::scan(&prereq_contents, dependency_ctx.settings());
            let prereq_label = display_relative(prereq_rel);
            let prereq_task =
                lookup_staged_task(&prereq_scan, &prereq_label, prereq_id)?;
            if lane_for_status(prereq_task.status_symbol) != Some(0) {
                continue;
            }
            let Some(rebuilt) = replace_status_char(
                prereq_contents
                    .lines()
                    .nth(prereq_task.line_index)
                    .unwrap_or(""),
                '*',
            ) else {
                continue;
            };
            let ending =
                crate::native::task_dependencies::format::note_line_ending(
                    &prereq_contents,
                );
            let final_newline =
                crate::native::task_dependencies::format::has_final_newline(
                    &prereq_contents,
                );
            let mut next_lines: Vec<String> =
                prereq_contents.lines().map(str::to_string).collect();
            if let Some(line) = next_lines.get_mut(prereq_task.line_index) {
                *line = rebuilt;
            }
            let mut updated = next_lines.join(ending);
            if final_newline && !next_lines.is_empty() {
                updated.push_str(ending);
            }
            planner.stage(&prereq_abs, updated)?;
            promoted.push(format!("{prereq_label}#^{prereq_id}"));
        }
        if open_labels.is_empty() {
            continue;
        }
        let reasons = vec![BlockedReason {
            kind: "local_dependency",
            label: format!("waits on {}", open_labels.join(", ")),
        }];
        items[item_idx].result.link_guard =
            Some(LinkGuardJson::not_linked(&reasons, promoted, None));
        debug_assert!(
            items[item_idx].result.pomodoro_link_destination.is_none(),
            "forward-blocked :id items must stay unlinked"
        );
    }
    Ok(())
}

/// Re-derive `task_line` and the managed preview rows of each created task
/// from its final staged lines, after Pass 2 and the later post-passes.
fn refresh_settled_created_task_previews(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    identities: &DraftIdentities,
    draft_item_at: &HashMap<usize, usize>,
    items: &mut [PlannedCaptureItem],
) {
    use crate::native::task_dependencies::{
        blocks::{blocks_children_of, is_blocks_line, BlocksLine, BlocksLink},
        parse::{dependency_child_of, is_dependency_line},
    };
    for (occurrence, task) in identities {
        // `task_line` is the item's own new task, never one of its rows.
        if occurrence.is_row() || task.existing {
            continue;
        }
        let Some(&item_idx) = draft_item_at.get(&occurrence.item) else {
            continue;
        };
        let Ok(located) = locate_task_by_block_id(
            ctx,
            planner,
            bob_dir,
            &task.home,
            &task.block_id,
        ) else {
            continue;
        };
        let Ok(contents) = current_note_text(planner, &located.target) else {
            continue;
        };
        let lines: Vec<&str> = contents.lines().collect();
        let Some(line) = lines.get(located.line) else {
            continue;
        };
        let result = &mut items[item_idx].result;
        result.task_line = line.to_string();
        let Some(parent_at) = result
            .preview_rows
            .iter()
            .position(|row| row.role == output::PreviewRowRole::Parent)
        else {
            continue;
        };
        result.preview_rows[parent_at].text = line.to_string();
        let fenced = crate::native::task_status_hooks::fenced_lines(
            &lines,
            0..lines.len(),
        );
        let depends_on = dependency_child_of(&lines, &fenced, located.line)
            .map(|child| lines[child.line_index].to_string());
        // The item's own `*` already has a line on the card. The managed
        // line says more only when another task's `&` added to it.
        let own_blocks = blocked_by_own_star(result, task);
        let is_own = |link: &BlocksLink| {
            own_blocks.iter().any(|(note, block_id)| {
                link.block_id == *block_id
                    && if link.target.is_empty() {
                        *note == task.home
                    } else {
                        // A link may name a nested note by its last parts.
                        note.with_extension("").ends_with(&link.target)
                    }
            })
        };
        let blocks = blocks_children_of(&lines, &fenced, located.line)
            .into_iter()
            .find(|child| {
                matches!(
                    &child.parsed,
                    BlocksLine::Accepted { links, .. }
                        if !links.iter().all(is_own)
                )
            })
            .map(|child| lines[child.line_index].to_string());
        let rows = &mut result.preview_rows;
        let after = settle_managed_row(
            rows,
            parent_at + 1,
            is_dependency_line,
            depends_on,
        );
        settle_managed_row(rows, after, is_blocks_line, blocks);
    }
}

/// Every task an item of this batch created, and how to find it in its final
/// note. A project's rows and the existing tasks an item selects are left out.
fn new_tasks(
    identities: &DraftIdentities,
    draft_item_at: &HashMap<usize, usize>,
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
) -> Vec<NewTask> {
    let named = identities.iter().filter_map(|(occurrence, task)| {
        let created = !occurrence.is_row() && !task.existing;
        Some(NewTask {
            item: *draft_item_at.get(&occurrence.item).filter(|_| created)?,
            note: absolute_note(bob_dir, &task.home),
            found_by: FoundBy::BlockId(task.block_id.clone()),
        })
    });
    let mut tasks: Vec<NewTask> = named.collect();
    for followed in planner.followed_tasks() {
        // It may have been given an ID after all.
        if !tasks.iter().any(|task| task.item == followed.item) {
            tasks.push(NewTask {
                item: followed.item,
                note: followed.note.clone(),
                found_by: FoundBy::Line(followed.line),
            });
        }
    }
    tasks
}

/// Where the task of each item at `positions` is staged. An item without one
/// is left out.
fn drafted_tasks(
    positions: &[usize],
    identities: &DraftIdentities,
    draft_item_at: &HashMap<usize, usize>,
    items: &[PlannedCaptureItem],
    routed: &[RoutedTaskMove],
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
) -> Vec<DraftedTask> {
    let task_at = |position: usize| {
        let planned = *draft_item_at.get(&position)?;
        let result = &items[planned].result;
        let named = identities
            .get(&DraftOccurrence::item(position))
            .map(|task| (task.home.clone(), task.block_id.clone()))
            // No draft reference can name an existing task whose recipe
            // the item edits, nor one of several that it selects.
            .or_else(|| {
                let id = result.block_id.clone()?;
                Some((PathBuf::from(&result.relative_target), id))
            });
        let (note, found_by) = match named {
            Some((home, id)) => {
                let landed = routed.iter().find_map(|moved| {
                    (moved.source == bob_dir.join(&home)
                        && moved.old_block_id.as_ref() == Some(&id))
                    .then_some((&moved.dest_relative, &moved.new_block_id))
                });
                match landed {
                    Some((dest, new_id)) => {
                        let id = new_id.clone().unwrap_or(id);
                        (PathBuf::from(dest), FoundBy::BlockId(id))
                    }
                    None => (home, FoundBy::BlockId(id)),
                }
            }
            None => {
                let mut followed = planner.followed_tasks().iter();
                let task = followed.find(|task| task.item == planned)?;
                let note = task.note.strip_prefix(bob_dir).ok()?;
                (note.to_path_buf(), FoundBy::Line(task.line))
            }
        };
        Some(DraftedTask {
            position,
            note,
            found_by,
        })
    };
    positions.iter().filter_map(|at| task_at(*at)).collect()
}

/// Note and block ID of every task that this item's own `*` makes wait for
/// `task`.
fn blocked_by_own_star(
    result: &CaptureItemResult,
    task: &DraftIdentity,
) -> Vec<(PathBuf, String)> {
    let home = super::dependencies::display_relative(&task.home);
    result
        .dependency_update
        .iter()
        .chain(&result.dependency_updates)
        .filter(|update| {
            update.role == output::DependencyUpdateRole::BlockedTask
                && update.prerequisites.iter().any(|blocker| {
                    blocker.note == home && blocker.block_id == task.block_id
                })
        })
        .filter_map(|update| {
            Some((
                PathBuf::from(&update.dependent_note),
                update.dependent_block_id.clone()?,
            ))
        })
        .collect()
}

/// Make the managed rows that `is_kind` accepts show exactly `line`: in
/// their own place when there is one, else at `insert_at`. Every other row
/// keeps its place. Returns where the next managed row goes.
fn settle_managed_row(
    rows: &mut Vec<output::PreviewRowJson>,
    insert_at: usize,
    is_kind: fn(&str) -> bool,
    line: Option<String>,
) -> usize {
    let is_stale = |row: &output::PreviewRowJson| {
        row.role == output::PreviewRowRole::Managed && is_kind(&row.text)
    };
    let at = rows.iter().position(is_stale).unwrap_or(insert_at);
    rows.retain(|row| !is_stale(row));
    let Some(text) = line else {
        return insert_at;
    };
    rows.insert(
        at,
        output::PreviewRowJson::new(text, 1, output::PreviewRowRole::Managed),
    );
    at + 1
}

/// Show each existing task that owns a forward edge as Pass 2 left it. Its
/// card was built with its item, before that edge was written.
fn refresh_existing_owner_cards(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    ctx: &DependencyContext,
    forward_edges: &[DraftEdge],
    identities: &DraftIdentities,
    draft_item_at: &HashMap<usize, usize>,
    items: &mut [PlannedCaptureItem],
) {
    let owners: BTreeSet<DraftOccurrence> =
        forward_edges.iter().map(|edge| edge.owner).collect();
    for owner in owners {
        let Some(task) = identities.get(&owner).filter(|task| task.existing)
        else {
            continue;
        };
        let Some(&item_idx) = draft_item_at.get(&owner.item) else {
            continue;
        };
        let absolute = absolute_note(bob_dir, &task.home);
        let Ok(contents) = current_note_text(planner, &absolute) else {
            continue;
        };
        let scan = note_tasks::scan(&contents, ctx.settings());
        let label = display_relative(&task.home);
        let Ok(settled) = lookup_staged_task(&scan, &label, &task.block_id)
        else {
            continue;
        };
        let result = &mut items[item_idx].result;
        match result.kind {
            "task_dependency" => {
                result.task_line = contents
                    .lines()
                    .nth(settled.line_index)
                    .unwrap_or_default()
                    .to_string();
                result.status_symbol = Some(settled.status_symbol);
                result.status_name = Some(settled.status_name.clone());
                result.status_changed = Some(
                    result.previous_status_symbol
                        != Some(settled.status_symbol),
                );
            }
            "sub_bullet" => {
                result.parent_line = Some(settled.line_index + 1);
                result.parent_status_symbol = Some(settled.status_symbol);
                result.parent_status_name = Some(settled.status_name.clone());
            }
            _ => {}
        }
    }
}

/// One parsed execution item as the draft table sees it. Anchors only
/// name tasks this capture creates; existing-task selections never
/// anchor. A project-note creation brings its rows instead: its slug names
/// the note, whose own task is `^prj`.
fn execution_draft_target(
    position: usize,
    item: &capture_language::ParsedCaptureItem,
) -> capture_language::draft_refs::DraftItemTarget {
    use capture_language::draft_refs::{
        existing_task_title, short_title, DraftProject,
    };
    use capture_language::CaptureKind;
    let parsed = &item.parsed;
    let project = match &parsed.kind {
        CaptureKind::ProjectNote { block_id, .. } => Some(DraftProject::new(
            parsed.route.as_deref(),
            block_id,
            &parsed.sub_bullets,
        )),
        _ => None,
    };
    let (can_be_target, explicit_id, kind_word) = match &parsed.kind {
        CaptureKind::Task => (true, None, "task"),
        CaptureKind::TaskWithBlockId { block_id } => {
            (true, Some(block_id.clone()), "task")
        }
        CaptureKind::Pomodoro {
            block_id,
            start,
            close,
            ..
        } => {
            if start.is_some() {
                (false, None, "Pomodoro start")
            } else if close.is_some() {
                (false, None, "Pomodoro close")
            } else if parsed.body.trim().is_empty() {
                (true, None, "task")
            } else {
                (true, Some(block_id.clone()), "task")
            }
        }
        CaptureKind::ProjectNote { .. } => (true, None, "project note"),
        CaptureKind::TaskToggle { .. }
        | CaptureKind::PomodoroLink { .. }
        | CaptureKind::SubBullet { .. } => (true, None, "task"),
        CaptureKind::TaskTag { .. } => (false, None, "task-tag edit"),
        CaptureKind::TaskSaseBlock { .. } => (false, None, "SASE block edit"),
        CaptureKind::Bullet { .. } => (false, None, "section bullet"),
        CaptureKind::Transfer { .. } => (false, None, "transfer"),
        CaptureKind::Ref { .. } => (false, None, "reference"),
        CaptureKind::PomodoroNote => (false, None, "Pomodoro note"),
        CaptureKind::PomodoroAdjust { .. } => {
            (false, None, "Pomodoro session adjustment")
        }
        CaptureKind::PomodoroShift { .. } => {
            (false, None, "Pomodoro session shift")
        }
        CaptureKind::PomodoroSplit { .. } => (false, None, "Pomodoro split"),
        CaptureKind::PomodoroMerge { .. } => (false, None, "Pomodoro merge"),
        CaptureKind::PomodoroClose { .. } => (false, None, "Pomodoro close"),
        CaptureKind::PomodoroPast { .. } => (false, None, "Pomodoro past"),
        CaptureKind::PomodoroStart { .. } => (false, None, "Pomodoro start"),
        CaptureKind::TaskComplete { .. } => (false, None, "task completion"),
        CaptureKind::NotePull { .. } => (false, None, "note pull"),
        CaptureKind::RecordNote { .. } => (false, None, "record note"),
        CaptureKind::RecordUpdate { .. } => (false, None, "record update"),
        CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. } => (false, None, "notebook note"),
        CaptureKind::NotebookCreate { .. } => {
            (false, None, "notebook creation")
        }
    };
    let title = match (&parsed.route, selected_existing_task(parsed)) {
        (Some(route), Some(block_id)) => existing_task_title(route, block_id),
        _ => short_title(&parsed.body),
    };
    capture_language::draft_refs::DraftItemTarget {
        index: position,
        route: parsed.route.clone(),
        explicit_id,
        can_be_target,
        multi_target: item
            .fanout
            .as_ref()
            .is_some_and(|fanout| fanout.count > 1),
        project,
        title,
        kind_word: kind_word.to_string(),
        id_span: None,
        title_span: None,
        list_key: item
            .list
            .as_ref()
            .map(|list| (list.header_start, list.header_end)),
    }
}

/// The vault hint for an unknown anchor: when a draft-routed note on
/// disk already carries the `^id`, teach the vault locator. Bounded to
/// the draft's own routes, so the refusal itself stays I/O-light.
fn unknown_vault_hint(
    bob_dir: &Path,
    items: &[capture_language::ParsedCaptureItem],
    used: capture_language::draft_refs::DraftRefUse<'_>,
) -> Option<String> {
    let block_id = match used.draft_ref {
        capture_language::draft_refs::DraftRef::Anchor { block_id } => block_id,
        capture_language::draft_refs::DraftRef::Previous => return None,
    };
    let mut routes: Vec<&str> = Vec::new();
    for item in items {
        if let Some(route) = item.parsed.route.as_deref()
            && !routes.contains(&route)
        {
            routes.push(route);
        }
    }
    for route in routes {
        let path = bob_dir.join(format!("{route}.md"));
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !note_has_block_id(&text, block_id) {
            continue;
        }
        let note = route.rsplit('/').next().unwrap_or(route);
        return Some(format!(
            " (`{note}.md` already has `^{block_id}`; write \
             `{sigil}{route}:{block_id}`)",
            sigil = used.kind.sigil(),
        ));
    }
    None
}

/// Whether note text carries the `^id` token outside code spans and
/// wikilinks.
fn note_has_block_id(text: &str, block_id: &str) -> bool {
    let token = format!("^{block_id}");
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if text[index..].starts_with("[[") {
            if let Some(close) = text[index + 2..].find("]]") {
                index += 2 + close + 2;
                continue;
            }
            break;
        }
        if bytes[index] == b'`' {
            if let Some(next) = text[index + 1..].find('`') {
                index += 1 + next + 1;
                continue;
            }
            break;
        }
        if text[index..].starts_with(token.as_str())
            && text[index + token.len()..]
                .chars()
                .next()
                .is_none_or(|next| !is_block_id_char(next))
        {
            return true;
        }
        index += text[index..]
            .chars()
            .next()
            .map(|character| character.len_utf8())
            .unwrap_or(1);
    }
    false
}

/// ASCII block-ID bytes, matching the capture grammar.
fn is_block_id_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '-'
}

/// Whether an item may write clipboard rows, so clip provenance tracking
/// snapshots notes only for items that can need it.
fn item_may_clip(parsed: &ParsedCaptureText, request: &CaptureRequest) -> bool {
    parsed.has_clip_site() || request.forced_clip.is_some()
}

/// Record the clip rows the latest pushed item wrote, after every edit it
/// owns (including the idless-offer settle that follows each push).
fn track_item_clip_lines(
    clip_lines: &mut super::clip_blocks::ClipLineTracker,
    planner: &CaptureBatchPlanner,
    items: &[PlannedCaptureItem],
) {
    if let Some(last) = items.last() {
        clip_lines.track_item(planner, items.len() - 1, &last.result.clips);
    }
}

/// Settle every Markdown note changed by this capture after its final
/// agreement pass and before any batch tracker freezes line coordinates.
/// Dry-run and commit both consume the same planner postimages.
///
/// `day_shift` maps the lines of the daily note from before the agent links
/// went in. The trackers and the agreement rows know those links already;
/// every other reported line takes both steps.
fn settle_capture_notes(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    block_tracker: &mut super::pomodoro_blocks::PomodoroBlockTracker,
    task_tracker: &mut TaskBlockTracker,
    clip_lines: &mut super::clip_blocks::ClipLineTracker,
    items: &mut [PlannedCaptureItem],
    applied: &mut AppliedInboxRoutes,
    offer_closes: &mut [OfferCloseJson],
    type_agreement: &mut [TypeAgreementJson],
    move_choice: &mut super::move_choice::MoveChoiceReport,
    day_shift: &BTreeMap<usize, usize>,
) -> Result<(), CaptureError> {
    let changed_notes = planner.changed_notes();
    let staged = changed_notes.iter();
    let context = SettleContext::with_staged_files(
        bob_dir,
        staged.map(|(path, text)| (path.as_path(), text.as_str())),
    );

    // Settle each note, collecting the post-settle map plus contents so
    // every emitted 1-based coordinate can be forwarded. Keys are absolute
    // paths for direct comparison with tracker targets and item targets.
    let mut maps: BTreeMap<PathBuf, (BTreeMap<usize, usize>, String)> =
        BTreeMap::new();
    let mut relative_names: BTreeMap<PathBuf, String> = BTreeMap::new();
    for (target, contents) in changed_notes {
        let relative = target.strip_prefix(bob_dir).unwrap_or(&target);
        let settled = context.settle_written_note(relative, &contents);
        if !settled.changed {
            continue;
        }
        task_tracker.remap_settled_note(&target, &settled.line_map);
        clip_lines.remap_settled_note(&target, &settled.line_map);
        let relative_display = super::dependencies::display_relative(
            target.strip_prefix(bob_dir).unwrap_or(&target),
        );
        maps.insert(
            target.clone(),
            (settled.line_map, settled.contents.clone()),
        );
        relative_names.insert(target.clone(), relative_display);
        planner.stage(&target, settled.contents)?;
    }
    planner.guard_settle(&context);
    // Day file for ledger/entry coordinates (pomodoro links, successor
    // link lines, type-agreement lines).
    let day_abs = crate::native::pomodoro::day_file_for(bob_dir);
    let day_settled = maps.get(&day_abs).cloned();
    if !day_shift.is_empty()
        && let Some(text) = planner.peek_text(&day_abs)
    {
        let settled = day_settled.as_ref().map(|(map, _)| map);
        let both = day_shift
            .iter()
            .filter_map(|(old, new)| match settled {
                Some(map) => Some((*old, *map.get(new)?)),
                None => Some((*old, *new)),
            })
            .collect();
        maps.insert(day_abs.clone(), (both, text));
        relative_names.entry(day_abs.clone()).or_insert_with(|| {
            super::dependencies::display_relative(
                day_abs.strip_prefix(bob_dir).unwrap_or(&day_abs),
            )
        });
    }
    if maps.is_empty() {
        return Ok(());
    }
    let day_entry = maps.get(&day_abs).cloned();

    // Remap one 1-based line through a settled map, falling back to a
    // block-ID lookup in the settled text when the pre-settle line has no
    // map entry (its line was removed). Never leaves a stale number when
    // the row survives.
    fn remap_line(
        old_line: usize,
        block_id: Option<&str>,
        map: &BTreeMap<usize, usize>,
        settled_contents: &str,
    ) -> usize {
        if old_line == 0 {
            return old_line;
        }
        if let Some(mapped) = map.get(&(old_line.saturating_sub(1))) {
            return mapped + 1;
        }
        if let Some(id) = block_id.filter(|id| !id.is_empty()) {
            for (index, line) in settled_contents.lines().enumerate() {
                if crate::native::collect_done::trailing_block_id_in_line(line)
                    .as_deref()
                    == Some(id)
                {
                    return index + 1;
                }
            }
        }
        old_line
    }
    // Find a settled map by vault-relative display path (e.g. note_path
    // fields) or by absolute path.
    let map_for_relative =
        |relative: &str| -> Option<(BTreeMap<usize, usize>, String)> {
            // Relative names in reports use forward slashes.
            for (abs, (map, contents)) in &maps {
                if let Some(name) = relative_names.get(abs)
                    && name == relative
                {
                    return Some((map.clone(), contents.clone()));
                }
                // Also match by file name when the report stores a basename.
                if abs.file_name().and_then(|name| name.to_str())
                    == Some(relative)
                {
                    return Some((map.clone(), contents.clone()));
                }
            }
            // Fall back to joining against the vault.
            let abs = bob_dir.join(relative);
            maps.get(&abs).cloned()
        };

    let remap_close = |close: &mut super::output::PomodoroCloseSummaryJson,
                       map: &BTreeMap<usize, usize>,
                       contents: &str| {
        close.pomodoro_line =
            remap_line(close.pomodoro_line, None, map, contents);
        for link in &mut close.task_links {
            link.ledger_line =
                remap_line(link.ledger_line, None, map, contents);
        }
        for task in &mut close.tasks {
            task.ledger_line =
                remap_line(task.ledger_line, None, map, contents);
        }
        if let Some(next) = close.next_pomodoro.as_mut() {
            next.line = remap_line(next.line, None, map, contents);
        }
        let lines = contents.lines().collect::<Vec<_>>();
        if let Some(section) =
            crate::native::pomodoro::pomodoros_section_range(&lines)
        {
            close.pomodoro_section_offset = close
                .pomodoro_line
                .saturating_sub(1)
                .saturating_sub(section.start);
        }
    };

    let remap_start = |start: &mut super::batch::PomodoroStartSummary,
                       map: &BTreeMap<usize, usize>,
                       contents: &str| {
        start.pomodoro_line =
            remap_line(start.pomodoro_line, None, map, contents);
        if let Some(tasks) = start.tasks.as_mut() {
            for task in tasks {
                task.ledger_line =
                    remap_line(task.ledger_line, None, map, contents);
            }
        }
        for task in &mut start.dropped {
            task.ledger_line =
                remap_line(task.ledger_line, None, map, contents);
        }
        if let Some(override_) = start.r#override.as_mut() {
            if let Some(previous) = override_.previous.as_mut() {
                previous.pomodoro_line =
                    remap_line(previous.pomodoro_line, None, map, contents);
            }
            if let Some(demoted) = override_.demoted.as_mut() {
                demoted.pomodoro_line =
                    remap_line(demoted.pomodoro_line, None, map, contents);
            }
        }
        if let Some(run) = start.event_run.as_mut() {
            for event in &mut run.events {
                event.line = remap_line(event.line, None, map, contents);
            }
        }
        if let Some(fit) = start.default_fit.as_mut() {
            fit.event.line = remap_line(fit.event.line, None, map, contents);
        }
        if let Some(conflict) = start.event_conflict.as_mut() {
            conflict.event.line =
                remap_line(conflict.event.line, None, map, contents);
        }
        if let Some(event) = start.event_in_progress.as_mut() {
            event.event.line =
                remap_line(event.event.line, None, map, contents);
        }
    };

    let remap_past = |past: &mut super::output::PomodoroPastSummaryJson,
                      map: &BTreeMap<usize, usize>,
                      contents: &str| {
        past.line = remap_line(past.line, None, map, contents);
        past.target.line = remap_line(past.target.line, None, map, contents);
        for trim in &mut past.trims {
            trim.line = remap_line(trim.line, None, map, contents);
        }
        if let Some(segment) = past.segment.as_mut()
            && let Some(line) = segment.line.as_mut()
        {
            *line = remap_line(*line, None, map, contents);
        }
        remap_close(&mut past.close, map, contents);
    };

    // Forward item rows that name a routed task through its inbox-route
    // move before settle remaps. Matches the tracker's
    // `remap_routed_tasks` identity (block ID, else source line) so a
    // pulled or completed row follows its task to the destination note at
    // its pre-settle landing line; the settle remap below then forwards it
    // to the post-settle line.
    for item in items.iter_mut() {
        let forward_row = |note_path: &mut String,
                           block_id: &mut String,
                           line: &mut usize| {
            for movement in applied.moves.iter() {
                if movement.source_relative != *note_path {
                    continue;
                }
                let matches = match movement.old_block_id.as_deref() {
                    Some(id) => *block_id == id,
                    None => block_id.is_empty() && *line == movement.old_line,
                };
                if !matches {
                    continue;
                }
                *note_path = movement.dest_relative.clone();
                *block_id = movement.new_block_id.clone().unwrap_or_default();
                *line = movement.new_line;
                break;
            }
        };
        if let Some(pull) = item.result.note_pull.as_mut() {
            for row in pull.successors.iter_mut() {
                forward_row(
                    &mut row.note_path,
                    &mut row.block_id,
                    &mut row.line,
                );
            }
        }
        if let Some(complete) = item.result.task_complete.as_mut() {
            for row in complete
                .unblocked
                .iter_mut()
                .chain(complete.keep_moving.iter_mut())
                .chain(complete.relation_successors.iter_mut())
            {
                forward_row(
                    &mut row.note_path,
                    &mut row.block_id,
                    &mut row.line,
                );
            }
            for (note_path, block_id, line) in complete
                .subtasks
                .iter_mut()
                .map(|row| {
                    (&mut row.note_path, &mut row.block_id, &mut row.line)
                })
                .chain(complete.subtasks_left_open.iter_mut().map(|row| {
                    (&mut row.note_path, &mut row.block_id, &mut row.line)
                }))
                .chain(complete.still_blocked.iter_mut().map(|row| {
                    (&mut row.note_path, &mut row.block_id, &mut row.line)
                }))
            {
                forward_row(note_path, block_id, line);
            }
            for held in complete.relation_held.iter_mut() {
                forward_row(
                    &mut held.note_path,
                    &mut held.block_id,
                    &mut held.line,
                );
            }
        }
        for row in item
            .result
            .relation_successors
            .iter_mut()
            .chain(item.result.relation_merge_output.offer_rows.iter_mut())
        {
            forward_row(&mut row.note_path, &mut row.block_id, &mut row.line);
        }
        for held in item.result.relation_held.iter_mut() {
            forward_row(
                &mut held.note_path,
                &mut held.block_id,
                &mut held.line,
            );
        }
    }

    // Forward routed landings to their post-settle lines.
    for movement in applied.moves.iter_mut() {
        if let Some((map, contents)) = maps.get(&movement.dest) {
            movement.new_line = remap_line(
                movement.new_line,
                movement.new_block_id.as_deref(),
                map,
                contents,
            );
        }
    }
    // Forward the report's embedded moved.line to match.
    for (index, candidate) in applied.report.candidates.iter_mut().enumerate() {
        let Some(movement) =
            applied.moves.iter().find(|move_| move_.candidate == index)
        else {
            continue;
        };
        if let Some(moved) = candidate.moved.as_mut()
            && let Some(object) = moved.as_object_mut()
        {
            object.insert(
                "line".to_string(),
                serde_json::json!(movement.new_line),
            );
        }
    }
    // Forward offer-close rows (pre-settle staged lines).
    for close in offer_closes.iter_mut() {
        if let Some((map, contents)) = map_for_relative(&close.note_path) {
            close.line = remap_line(
                close.line,
                Some(close.block_id.as_str()),
                &map,
                &contents,
            );
        }
    }
    // Type-agreement lines live in the day file.
    if let Some((map, contents)) = day_settled {
        block_tracker.remap_settled_note(&map);
        for entry in type_agreement.iter_mut() {
            entry.line = remap_line(entry.line, None, &map, &contents);
        }
    }
    // Move-choice rows: task rows live in the parent note, pomodoro rows
    // live in the day file.
    if let Some(slots) = move_choice.slots.as_mut() {
        for slot in slots.iter_mut() {
            if let Some((map, contents)) = map_for_relative(&slot.parent) {
                for row in slot.rows.iter_mut() {
                    row.line = remap_line(
                        row.line,
                        row.block_id.as_deref(),
                        &map,
                        &contents,
                    );
                }
            }
            if let Some((day_map, day_contents)) = day_entry.clone() {
                for row in slot.rows.iter_mut() {
                    if let Some(pomodoro) = row.pomodoro.as_mut() {
                        pomodoro.line = remap_line(
                            pomodoro.line,
                            None,
                            &day_map,
                            &day_contents,
                        );
                    }
                }
            }
        }
    }

    // Forward every per-item line coordinate that names a settled note.
    for item in items.iter_mut() {
        let target_abs = Path::new(&item.result.target).to_path_buf();
        let target_map = maps.get(&target_abs).cloned();
        if let Some((day_map, day_contents)) = day_entry.clone() {
            if let Some(close) = item.result.pomodoro_close.as_mut() {
                remap_close(close, &day_map, &day_contents);
            }
            if let Some(start) = item.result.pomodoro_start.as_mut() {
                remap_start(start, &day_map, &day_contents);
            }
            if let Some(adjust) = item.result.pomodoro_adjust.as_mut() {
                adjust.pomodoro_line = remap_line(
                    adjust.pomodoro_line,
                    None,
                    &day_map,
                    &day_contents,
                );
            }
            if let Some(shift) = item.result.pomodoro_shift.as_mut() {
                shift.pomodoro_line = remap_line(
                    shift.pomodoro_line,
                    None,
                    &day_map,
                    &day_contents,
                );
            }
            if let Some(split) = item.result.pomodoro_split.as_mut() {
                split.entry_line =
                    remap_line(split.entry_line, None, &day_map, &day_contents);
                for created in &mut split.created {
                    created.line =
                        remap_line(created.line, None, &day_map, &day_contents);
                }
            }
            if let Some(merge) = item.result.pomodoro_merge.as_mut() {
                merge.entry_line =
                    remap_line(merge.entry_line, None, &day_map, &day_contents);
                for absorbed in &mut merge.absorbed {
                    absorbed.from_line = remap_line(
                        absorbed.from_line,
                        None,
                        &day_map,
                        &day_contents,
                    );
                }
            }
            if let Some(past) = item.result.pomodoro_past.as_mut() {
                remap_past(past, &day_map, &day_contents);
            }
            if let Some(reset) = item.result.pomodoro_reset.as_mut() {
                reset.previous_pomodoro_line = remap_line(
                    reset.previous_pomodoro_line,
                    None,
                    &day_map,
                    &day_contents,
                );
                reset.pomodoro_line = remap_line(
                    reset.pomodoro_line,
                    None,
                    &day_map,
                    &day_contents,
                );
            }
            for endpoint in [
                item.result.pomodoro_link_source.as_mut(),
                item.result.pomodoro_link_destination.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                endpoint.line =
                    remap_line(endpoint.line, None, &day_map, &day_contents);
            }
        }
        // parent_line refers to the item's own target note.
        if let (Some((map, _)), Some(parent_line)) =
            (target_map.clone(), item.result.parent_line.as_mut())
            && let Some(mapped) = map.get(&parent_line.saturating_sub(1))
        {
            *parent_line = mapped + 1;
        }
        // Project-note moved tasks and successors live in the new note
        // (the item target) or in the named successor note.
        if let Some(note) = item.result.project_note.as_mut() {
            if let Some((map, contents)) = target_map.clone() {
                for moved in note.moved_tasks.iter_mut() {
                    moved.line = remap_line(
                        moved.line,
                        Some(moved.block_id.as_str()),
                        &map,
                        &contents,
                    );
                }
            }
            if let Some(successors) = note.successors.as_mut() {
                for row in successors.iter_mut() {
                    // Successor rows name their own note_path; prefer it
                    // when that note settled, else fall back to the item
                    // target map.
                    if let Some((map, contents)) =
                        map_for_relative(&row.note_path)
                    {
                        row.line = remap_line(
                            row.line,
                            Some(row.block_id.as_str()),
                            &map,
                            &contents,
                        );
                    } else if let Some((map, contents)) = target_map.clone() {
                        row.line = remap_line(
                            row.line,
                            Some(row.block_id.as_str()),
                            &map,
                            &contents,
                        );
                    }
                    // Successor day links live in the day file.
                    if let (Some(link), Some((day_map, day_contents))) =
                        (row.link.as_mut(), day_entry.clone())
                    {
                        link.line = remap_line(
                            link.line,
                            None,
                            &day_map,
                            &day_contents,
                        );
                        link.entry_line = remap_line(
                            link.entry_line,
                            None,
                            &day_map,
                            &day_contents,
                        );
                    }
                }
            }
        }
        // Note-pull successors name their own note_path.
        if let Some(pull) = item.result.note_pull.as_mut() {
            for row in pull.successors.iter_mut() {
                if let Some((map, contents)) = map_for_relative(&row.note_path)
                {
                    row.line = remap_line(
                        row.line,
                        Some(row.block_id.as_str()),
                        &map,
                        &contents,
                    );
                }
                if let (Some(link), Some((day_map, day_contents))) =
                    (row.link.as_mut(), day_entry.clone())
                {
                    link.line =
                        remap_line(link.line, None, &day_map, &day_contents);
                    link.entry_line = remap_line(
                        link.entry_line,
                        None,
                        &day_map,
                        &day_contents,
                    );
                }
            }
        }
        // Task-complete rows (unblocked / keep-moving / relation) name
        // their own note_path.
        if let Some(complete) = item.result.task_complete.as_mut() {
            for row in complete
                .unblocked
                .iter_mut()
                .chain(complete.keep_moving.iter_mut())
                .chain(complete.relation_successors.iter_mut())
            {
                if let Some((map, contents)) = map_for_relative(&row.note_path)
                {
                    row.line = remap_line(
                        row.line,
                        Some(row.block_id.as_str()),
                        &map,
                        &contents,
                    );
                }
                if let (Some(link), Some((day_map, day_contents))) =
                    (row.link.as_mut(), day_entry.clone())
                {
                    link.line =
                        remap_line(link.line, None, &day_map, &day_contents);
                    link.entry_line = remap_line(
                        link.entry_line,
                        None,
                        &day_map,
                        &day_contents,
                    );
                }
            }
            for sub in
                complete
                    .subtasks
                    .iter_mut()
                    .map(|row| (&row.note_path, &row.block_id, &mut row.line))
                    .chain(complete.subtasks_left_open.iter_mut().map(|row| {
                        (&row.note_path, &row.block_id, &mut row.line)
                    }))
                    .chain(complete.still_blocked.iter_mut().map(|row| {
                        (&row.note_path, &row.block_id, &mut row.line)
                    }))
            {
                if let Some((map, contents)) = map_for_relative(sub.0) {
                    *sub.2 = remap_line(
                        *sub.2,
                        Some(sub.1.as_str()),
                        &map,
                        &contents,
                    );
                }
            }
            for held in complete.relation_held.iter_mut() {
                if let Some((map, contents)) = map_for_relative(&held.note_path)
                {
                    held.line = remap_line(
                        held.line,
                        Some(held.block_id.as_str()),
                        &map,
                        &contents,
                    );
                }
            }
            if let Some(ledger) = complete.ledger.as_mut()
                && let Some((day_map, day_contents)) = day_entry.clone()
            {
                for endpoint in
                    ledger
                        .struck_in
                        .iter_mut()
                        .chain(
                            ledger.moved.iter_mut().flat_map(|move_| {
                                [&mut move_.from, &mut move_.to]
                            }),
                        )
                        .chain(
                            ledger.dropped.iter_mut().flat_map(|drop| {
                                [&mut drop.from, &mut drop.to]
                            }),
                        )
                {
                    endpoint.line = remap_line(
                        endpoint.line,
                        None,
                        &day_map,
                        &day_contents,
                    );
                }
            }
        }
        // Relation successor offers on the item itself.
        for row in item
            .result
            .relation_successors
            .iter_mut()
            .chain(item.result.relation_merge_output.offer_rows.iter_mut())
        {
            if let Some((map, contents)) = map_for_relative(&row.note_path) {
                row.line = remap_line(
                    row.line,
                    Some(row.block_id.as_str()),
                    &map,
                    &contents,
                );
            }
        }
        for held in item.result.relation_held.iter_mut() {
            if let Some((map, contents)) = map_for_relative(&held.note_path) {
                held.line = remap_line(
                    held.line,
                    Some(held.block_id.as_str()),
                    &map,
                    &contents,
                );
            }
        }
    }
    Ok(())
}

/// Final agreement stage: run the shared applier over every open entry
/// whose direct children differ between the batch's original daily
/// snapshot and its staged daily. Entries map by header-base identity,
/// never by raw line number. Type inputs come from the planner's staged
/// files; when they are unavailable or incomplete the stage skips and
/// never blocks the gesture. Dry run and apply plan identical edits.
fn apply_type_agreement(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    day_file: &Path,
    day_relative: &Path,
    today: NaiveDate,
) -> Vec<TypeAgreementJson> {
    let Some((original, staged)) = planner.loaded_texts(day_file) else {
        return Vec::new();
    };
    if original == staged {
        return Vec::new();
    }
    let touched =
        crate::native::pomodoro_themes::agree_apply::touched_open_entry_lines(
            &original, &staged,
        );
    if touched.is_empty() {
        return Vec::new();
    }
    let catalog = match crate::native::pomodoro_themes::Catalog::load(
        bob_dir, today, false,
    ) {
        Ok(catalog) => catalog,
        Err(_) => return Vec::new(),
    };
    let sources = catalog.theme_sources();
    let mut staged_map = std::collections::BTreeMap::new();
    for (path, contents) in planner.staged_snapshot() {
        let Some(text) = contents else { continue };
        if let Ok(relative) = path.strip_prefix(bob_dir) {
            staged_map.insert(relative.to_path_buf(), text.clone());
        }
        staged_map.insert(path, text);
    }
    let mut lookup =
        crate::native::pomodoro_themes::agree_apply::SnapshotTaskTypeLookup::new(
            bob_dir,
            day_relative,
            &staged,
            staged_map,
        );
    let outcome =
        crate::native::pomodoro_themes::agree_apply::agree_ledger_entries(
            &staged,
            day_relative,
            &crate::native::pomodoro_themes::agree_apply::EntrySelector::Lines(
                touched,
            ),
            &mut lookup,
            &sources,
        );
    if !outcome.changed {
        return Vec::new();
    }
    if planner.stage(day_file, outcome.contents.clone()).is_err() {
        return Vec::new();
    }
    outcome
        .entries
        .into_iter()
        .map(|rename| {
            let added_names: Vec<String> = rename
                .added
                .iter()
                .map(|key| catalog.display_name(key, key))
                .collect();
            let removed_names: Vec<String> = rename
                .removed
                .iter()
                .map(|key| catalog.display_name(key, key))
                .collect();
            TypeAgreementJson {
                line: rename.line,
                before: rename.before,
                after: rename.after.clone(),
                reason:
                    crate::native::pomodoro_themes::agree_apply::agree_reason(
                        &added_names,
                        &removed_names,
                    ),
                added: rename.added,
                removed: rename.removed,
            }
        })
        .collect()
}

/// One reference item's verdict plus the display fields its result
/// and staged job need.
struct RefAssignment {
    intent: RefIntent,
    verdict: &'static str,
    path: Option<String>,
    title: Option<String>,
    reading_state: Option<String>,
    message: Option<String>,
}

/// Queueable library verdicts: the item would stage a new ref job.
/// Every other verdict (`in_library`, `in_intake`, `clipping`,
/// `duplicate`) queues nothing and never refuses.
fn is_ref_queueable_verdict(verdict: &str) -> bool {
    matches!(verdict, "not_found" | "legacy" | "unknown")
}

/// End of an item's head line in the raw draft: the UTF-8 byte offset
/// just before its line terminator, so splicing ` @<route>` there makes
/// the item's parent source explicit.
fn ref_head_line_end(raw_text: &str, start: usize) -> usize {
    let start = start.min(raw_text.len());
    let bytes = raw_text.as_bytes();
    let mut end = start;
    while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
        end += 1;
    }
    end
}

/// Whole-batch `ref_parent_required` refusal: every parsed item with a
/// default ref parent source whose verdict would queue refuses together,
/// in draft order. Returns `None` when no item refuses, so callers keep
/// their existing no-op and explicit-route paths.
fn ref_parent_required_refusal(
    request: &CaptureRequest,
    parsed_items: &[ParsedCaptureItem],
    assignments: &HashMap<usize, RefAssignment>,
) -> Option<CaptureError> {
    let mut items = Vec::new();
    for parsed_item in parsed_items {
        if parsed_item.ref_source
            != Some(crate::native::capture_language::RefParentSource::Default)
        {
            continue;
        }
        let Some(assignment) = assignments.get(&parsed_item.index) else {
            continue;
        };
        if !is_ref_queueable_verdict(assignment.verdict) {
            continue;
        }
        let insert_at = if parsed_item.template_row.is_some() {
            None
        } else {
            Some(ref_head_line_end(&request.raw_text, parsed_item.start))
        };
        items.push(RefParentRequiredItem {
            item: parsed_item.index + 1,
            url: assignment.intent.original.clone(),
            display: assignment.intent.display.clone(),
            verdict: assignment.verdict.to_string(),
            line: parsed_item.line_start,
            insert_at,
        });
    }
    if items.is_empty() {
        None
    } else {
        Some(CaptureError::ref_parent_required(items))
    }
}

/// Offline verdicts for every reference item in the draft, keyed by
/// item index. Library verdicts and the spool's pending keys are each
/// read once per batch. A `clipping` spool hit and a `duplicate`
/// repeat within the draft both win over the library verdict.
fn assign_ref_verdicts(
    request: &CaptureRequest,
    parsed_items: &[ParsedCaptureItem],
) -> HashMap<usize, RefAssignment> {
    let mut positions = Vec::new();
    for parsed_item in parsed_items {
        if let CaptureKind::Ref(intent) = &parsed_item.parsed.kind {
            positions.push((parsed_item.index, intent));
        }
    }
    if positions.is_empty() {
        return HashMap::new();
    }
    let intents: Vec<&UrlIntent> =
        positions.iter().map(|(_, intent)| &intent.intent).collect();
    let library = url_routing::library_verdicts(&request.bob_dir, &intents);
    let spool_keys = ref_jobs::pending_keys(&ref_jobs::jobs_dir());
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut assignments = HashMap::new();
    for ((index, intent), verdict) in positions.into_iter().zip(library) {
        let item_number = index + 1;
        let assignment =
            if let Some(first) = seen.get(intent.dedupe_key.as_str()) {
                RefAssignment {
                    intent: (*intent).clone(),
                    verdict: "duplicate",
                    path: None,
                    title: None,
                    reading_state: None,
                    message: Some(format!("same link as item {first}")),
                }
            } else if spool_keys.contains(intent.dedupe_key.as_str()) {
                RefAssignment {
                    intent: (*intent).clone(),
                    verdict: "clipping",
                    path: None,
                    title: None,
                    reading_state: None,
                    message: None,
                }
            } else {
                RefAssignment {
                    intent: (*intent).clone(),
                    verdict: verdict.verdict.as_str(),
                    path: verdict.path,
                    title: verdict.title,
                    reading_state: verdict.reading_state,
                    message: verdict.message,
                }
            };
        seen.entry(intent.dedupe_key.as_str())
            .or_insert(item_number);
        assignments.insert(index, assignment);
    }
    assignments
}

/// Refuse an album as a task home before anything stages. Valid albums
/// name their owner and record route; broken albums report their schema
/// problem without inventing an owner or offering an unsafe rewrite.
/// Returns `None` when the route is not an album, so ordinary task routes
/// pass through. Per-route policy decisions win; forced and
/// global routes that never pass through lexical candidates resolve
/// boundedly (one album head plus its owner chain) here instead.
fn album_task_home_refusal(
    bob_dir: &Path,
    policy: &capture_language::RecordRoutePolicy,
    route: &str,
) -> Option<CaptureError> {
    if route.is_empty() {
        return None;
    }
    match policy.route_decision(route) {
        Some(capture_language::PerRouteDecision::AlbumValid {
            record_type,
            album,
        }) => Some(CaptureError::usage_code(
            capture_language::album_holds_no_tasks_error(
                &album.stem,
                &record_type.id,
                album.owner.as_deref(),
            ),
            capture_language::ALBUM_HOLDS_NO_TASKS_CODE,
        )),
        Some(capture_language::PerRouteDecision::AlbumInvalid {
            paths,
            findings,
        }) => Some(CaptureError::usage_code(
            capture_language::album_task_home_invalid_message(
                route, paths, findings,
            ),
            capture_language::ALBUM_SCHEMA_INVALID_CODE,
        )),
        Some(capture_language::PerRouteDecision::DiscoveryIncomplete {
            errors,
        }) => Some(CaptureError::usage_code(
            format!(
                "`@{route}` cannot take tasks: record discovery did not complete ({}); retry once the vault scan succeeds",
                if errors.is_empty() {
                    "unknown scan failure".to_owned()
                } else {
                    errors.join("; ")
                },
            ),
            capture_language::RECORD_DISCOVERY_INCOMPLETE_CODE,
        )),
        Some(_) => None,
        None => {
            match super::super::records::context::RecordContext::resolve_route_head(
                bob_dir, route, None,
            ) {
                Ok(super::super::records::context::RecordKindResolution::Valid {
                    kind,
                    ..
                }) if kind.source_name() == "album" => {
                    let album = kind.album.clone()?;
                    Some(CaptureError::usage_code(
                        capture_language::album_holds_no_tasks_error(
                            &album.stem,
                            kind.record_type().id.as_str(),
                            album.owner.as_deref(),
                        ),
                        capture_language::ALBUM_HOLDS_NO_TASKS_CODE,
                    ))
                }
                Ok(super::super::records::context::RecordKindResolution::Invalid {
                    paths,
                    findings,
                    ..
                }) => Some(CaptureError::usage_code(
                    capture_language::album_task_home_invalid_message(
                        route, &paths, &findings,
                    ),
                    capture_language::ALBUM_SCHEMA_INVALID_CODE,
                )),
                Ok(
                    super::super::records::context::RecordKindResolution::DiscoveryIncomplete {
                        errors,
                    },
                ) => Some(CaptureError::usage_code(
                    format!(
                        "`@{route}` cannot take tasks: record discovery did not complete ({}); retry once the vault scan succeeds",
                        if errors.is_empty() {
                            "unknown scan failure".to_owned()
                        } else {
                            errors.join("; ")
                        },
                    ),
                    capture_language::RECORD_DISCOVERY_INCOMPLETE_CODE,
                )),
                _ => None,
            }
        }
    }
}

/// Refuse a home that takes neither tasks nor section bullets from capture:
/// an album, the bank hub, or the vault root.
fn taskless_home_refusal(
    bob_dir: &Path,
    policy: &capture_language::RecordRoutePolicy,
    route: &str,
) -> Option<CaptureError> {
    album_task_home_refusal(bob_dir, policy, route)
        .or_else(|| bank_task_home_refusal(route))
        .or_else(|| root_task_home_refusal(route))
}

/// Whether `bob capture` would refuse a task that inherits this `@@` home.
/// A notebook is not one of them: it takes the item as a note.
pub(crate) fn route_holds_no_tasks(bob_dir: &Path, route: &str) -> bool {
    let policy = capture_language::RecordRoutePolicy::default();
    taskless_home_refusal(bob_dir, &policy, route)
        .or_else(|| prose_task_home_refusal(bob_dir, route))
        .is_some()
        || crate::native::idea_notes::NoCaptures::for_note(
            &vault_links::VaultLinkResolver::new(bob_dir),
            &relative_target(Some(route)),
        )
        .is_some()
}

/// Refuse a task routed at the bank hub (`bank.md`). Identity is the
/// vault-root route `bank`, whatever its frontmatter says. The hub holds no
/// tasks; money tasks go to `@cash`.
fn bank_task_home_refusal(route: &str) -> Option<CaptureError> {
    if !capture_language::is_bank_hub_route(route) {
        return None;
    }
    Some(CaptureError::usage_code(
        capture_language::bank_holds_no_tasks_error(),
        capture_language::BANK_HOLDS_NO_TASKS_CODE,
    ))
}

/// Refuse a task routed at the configured vault root. Identity is the
/// vault-root route, whatever its file's frontmatter says and whether or not
/// the file exists, so it can never fall through to a nested namesake.
/// The root holds no tasks; the one-key fix sends the capture to the inbox.
fn root_task_home_refusal(route: &str) -> Option<CaptureError> {
    if !capture_language::is_vault_root_route(route) {
        return None;
    }
    Some(CaptureError::usage_code(
        capture_language::root_holds_no_tasks_error(),
        capture_language::ROOT_HOLDS_NO_TASKS_CODE,
    ))
}

/// Refuse a task routed at a prose note. Identity is the destination
/// file's frontmatter (`type: [[prose]]` or legacy `[[article]]`), from a
/// bounded read of that one path. Section bullets keep working.
fn prose_task_home_refusal(
    bob_dir: &Path,
    route: &str,
) -> Option<CaptureError> {
    if !route_is_prose_note(bob_dir, route) {
        return None;
    }
    Some(CaptureError::usage_code(
        capture_language::prose_holds_no_tasks_error(route),
        capture_language::PROSE_HOLDS_NO_TASKS_CODE,
    ))
}

pub(crate) fn route_is_prose_note(bob_dir: &Path, route: &str) -> bool {
    if route.is_empty() {
        return false;
    }
    let path = bob_dir.join(route_label(route));
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return false;
    };
    crate::native::projects::parse_frontmatter(&contents).is_some_and(
        |frontmatter| {
            crate::native::projects::frontmatter_is_prose(&frontmatter)
        },
    )
}

/// Whether an item kind writes its body to its route's note (or targets
/// tasks in it). Record, notebook, transfer, ref-parent, project-note,
/// and note-pull items own their destinations elsewhere and are excluded
/// so this guard never masks their own diagnostics.
fn is_album_guarded_task_kind(kind: &CaptureKind) -> bool {
    !matches!(
        kind,
        CaptureKind::RecordNote { .. }
            | CaptureKind::RecordUpdate { .. }
            | CaptureKind::NotebookNote { .. }
            | CaptureKind::NotebookSubNote { .. }
            | CaptureKind::NotebookCreate { .. }
            | CaptureKind::Transfer { .. }
            | CaptureKind::Ref(_)
            | CaptureKind::ProjectNote { .. }
            | CaptureKind::NotePull { .. }
    )
}

/// Prose notes accept section bullets (`CaptureKind::Bullet`) and refuse
/// the other album-guarded kinds, which would write `#task` lines.
fn is_prose_guarded_task_kind(kind: &CaptureKind) -> bool {
    is_album_guarded_task_kind(kind)
        && !matches!(kind, CaptureKind::Bullet { .. })
}

pub(super) fn capture_error_context(
    item_number: usize,
    parsed_item: &ParsedCaptureItem,
) -> String {
    let context = match &parsed_item.template_row {
        Some(row) => format!("template row {} (line {})", row.row, row.line),
        None => format!(
            "capture item {item_number} starting on line {}",
            parsed_item.line_start
        ),
    };
    parsed_item
        .fanout
        .as_ref()
        .map_or(context.clone(), |fanout| {
            format!("{context} (target {})", fanout.marker)
        })
}

fn expect_guard_message(raw: &str, window: &str) -> String {
    format!("your timeline changed since the preview: {raw} now means {window}")
}

fn refuse_took_item_count(
    request: &CaptureRequest,
    items: &[ParsedCaptureItem],
) -> Result<(), CaptureError> {
    if request.took.is_none() {
        return Ok(());
    }
    let count = items
        .iter()
        .filter(|item| {
            matches!(item.parsed.kind, CaptureKind::TaskComplete { .. })
        })
        .count();
    match count {
        0 => Err(CaptureError::usage_code(
            "--took applies to exactly one whole-item !note:id close",
            "took_needs_close",
        )),
        1 => Ok(()),
        _ => Err(CaptureError::io_code(
            "--took applies to exactly one whole-item !note:id close; this draft has more than one",
            "took_ambiguous",
        )),
    }
}

fn parse_took_window_minutes(window: &str) -> Option<(i64, i64)> {
    let (start, end) = window.split_once('-')?;
    if start.len() != 4 || end.len() != 4 {
        return None;
    }
    let start_hhmm: i64 = start.parse().ok()?;
    let end_hhmm: i64 = end.parse().ok()?;
    Some((
        (start_hhmm / 100) * 60 + (start_hhmm % 100),
        (end_hhmm / 100) * 60 + (end_hhmm % 100),
    ))
}

fn honor_took_expect_windows(
    request: &CaptureRequest,
    planned: &PlannedCaptureItem,
    expect_list: Option<&Vec<String>>,
    expect_index: &mut usize,
    last_expect_guard: &mut Option<(String, String)>,
    recorded_past_windows: &mut Vec<(i64, i64)>,
) -> Result<(), CaptureError> {
    let Some(took) = planned.result.took.as_ref() else {
        return Ok(());
    };
    let Some(row) = took.row.as_ref() else {
        return Ok(());
    };
    if let Some(expected) = expect_list {
        let actual = row.window.clone();
        let raw = request.took_raw.clone().unwrap_or_default();
        let want = expected.get(*expect_index);
        let matched = want.is_some_and(|entry| {
            is_valid_expect_window(entry) && entry == &actual
        });
        if !matched {
            return Err(CaptureError::past_windows_changed(
                expect_guard_message(&raw, &actual),
            ));
        }
        *last_expect_guard = Some((raw, actual));
        *expect_index += 1;
    }
    if let Some(window) = parse_took_window_minutes(&row.window) {
        recorded_past_windows.push(window);
    }
    Ok(())
}

fn is_valid_expect_window(entry: &str) -> bool {
    let Some((left, right)) = entry.split_once('-') else {
        return false;
    };
    if left.len() != 4 || right.len() != 4 {
        return false;
    }
    if !left.bytes().all(|b| b.is_ascii_digit())
        || !right.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    for part in [left, right] {
        let hour: u32 = part[..2].parse().unwrap_or(99);
        let minute: u32 = part[2..].parse().unwrap_or(99);
        if hour > 23 || minute > 59 {
            return false;
        }
    }
    true
}

/// Resolve every task in a target run against the same staged snapshots
/// before any member of the group can edit them. Canonical paths collapse
/// symlink aliases, and the scanned task ID is the resolved identity.
fn validate_fanout_target_group(
    request: &CaptureRequest,
    planner: &mut CaptureBatchPlanner,
    items: &[ParsedCaptureItem],
) -> Result<(), CaptureError> {
    let settings = note_tasks::read_settings(&request.bob_dir);
    let mut seen: HashMap<(PathBuf, String), String> = HashMap::new();
    for item in items {
        let Some((route, block_id)) = fanout_task_target(&item.parsed) else {
            continue;
        };
        let relative = relative_target(Some(route));
        let absolute = request.bob_dir.join(&relative);
        let contents =
            planner.read_existing(&absolute).map_err(|mut error| {
                error.message = format!(
                    "{}: {}",
                    capture_error_context(item.index + 1, item),
                    error.message
                );
                error
            })?;
        let scan = note_tasks::scan(&contents, &settings);
        let task =
            scan.lookup_capture_task(route, block_id)
                .map_err(|message| {
                    CaptureError::io(format!(
                        "{}: {message}",
                        capture_error_context(item.index + 1, item)
                    ))
                })?;
        let path_key = std::fs::canonicalize(&absolute)
            .unwrap_or_else(|_| absolute.clone());
        let resolved_id =
            task.block_id.as_deref().unwrap_or(block_id).to_string();
        let key = (path_key, resolved_id);
        if let Some(first_marker) = seen.get(&key) {
            let marker = item
                .fanout
                .as_ref()
                .map(|fanout| fanout.marker.as_str())
                .unwrap_or("target");
            return Err(CaptureError::usage_code(
                format!(
                    "{}: `{marker}` resolves to the same task as `{first_marker}`; name each task once",
                    capture_error_context(item.index + 1, item)
                ),
                "duplicate_capture_target",
            ));
        }
        let marker = item
            .fanout
            .as_ref()
            .map(|fanout| fanout.marker.clone())
            .unwrap_or_else(|| format!("@{route}+{block_id}"));
        seen.insert(key, marker);
    }
    Ok(())
}

fn fanout_task_target(parsed: &ParsedCaptureText) -> Option<(&str, &str)> {
    let route = parsed.route.as_deref()?;
    match &parsed.kind {
        CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId(block_id),
            ..
        }
        | CaptureKind::TaskToggle { block_id, .. }
        | CaptureKind::TaskTag { block_id }
        | CaptureKind::TaskSaseBlock { block_id } => {
            Some((route, block_id.as_str()))
        }
        _ => None,
    }
}

fn dedupe_fanout_group_warnings(
    warnings: &mut Vec<CaptureWarning>,
    warning_start: usize,
    group_key: Option<usize>,
    seen_by_group: &mut HashMap<usize, HashSet<String>>,
) {
    let Some(group_key) = group_key else {
        return;
    };
    let seen = seen_by_group.entry(group_key).or_default();
    let mut index = warning_start;
    while index < warnings.len() {
        let message = warnings[index].message().into_owned();
        if seen.insert(message) {
            index += 1;
        } else {
            warnings.remove(index);
        }
    }
}

pub(super) fn read_capture_clipboard(
    snapshot: &mut ClipSnapshot,
    request: &ClipRequest,
) -> Result<FanoutClipboardRead, CaptureError> {
    match &request.source {
        ClipSource::Pinned(_) => Err(CaptureError::io(
            "clipboard capture invariant failed: a saved clip never reads the clipboard",
        )),
        // The draft parse refuses these; this keeps a structured caller from
        // turning one into a later read.
        ClipSource::Pending { .. } => Err(CaptureError::usage_code(
            capture_language::clip_not_expanded_error(&request.token()),
            capture_language::CLIP_NOT_EXPANDED_CODE,
        )),
        ClipSource::Current => {
            let value = snapshot.live_value().map_err(CaptureError::io)?;
            snapshot.selected_values.push(value.clone());
            Ok(FanoutClipboardRead::Current(value))
        }
        ClipSource::History { count } => {
            let count = count.get();
            let live = snapshot.live_value().map_err(CaptureError::io)?;
            if snapshot.history.is_none() {
                let largest =
                    snapshot.max_history_count.unwrap_or(count).max(count);
                snapshot.history =
                    Some(capture_clip::read_clipboard_history_with_current(
                        live, largest,
                    ));
            }
            let stored =
                snapshot.history.as_ref().expect("history read just cached");
            match stored {
                Ok(agreed) => {
                    // Each item takes the first N values and the first N
                    // provenance entries of the shared largest-count read.
                    let values: Vec<_> =
                        agreed.values.iter().take(count).cloned().collect();
                    snapshot.selected_values.extend(values.iter().cloned());
                    Ok(FanoutClipboardRead::History(
                        capture_clip::AgreedClipboardHistory {
                            values,
                            provider: agreed.provider,
                            entries: agreed
                                .entries
                                .iter()
                                .take(count)
                                .cloned()
                                .collect(),
                        },
                    ))
                }
                Err(error) => Err(match error.code {
                    Some(code) => {
                        CaptureError::io_code(error.message.clone(), code)
                    }
                    None => CaptureError::io(error.message.clone()),
                }),
            }
        }
    }
}

fn shell_quote_listen_url(url: &str) -> String {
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

fn listen_hint_for_unchanged(
    cleaned_url: &str,
    parent_route: &str,
    source: crate::native::capture_language::RefParentSource,
) -> String {
    let parent = if source
        == crate::native::capture_language::RefParentSource::Default
    {
        String::new()
    } else {
        format!(" -P {parent_route}")
    };
    format!(
        "no new listen job was queued · to attach audio run: bob ref create {}{parent} -L",
        shell_quote_listen_url(cleaned_url),
    )
}

/// Plan one reference item: resolve the canonical parent before staging
/// anything, then report an honest result with no vault write, plus a staged
/// ref job when the link still needs clipping. Queued items preview the exact
/// parent task line the worker's fallback writes, so the fallback matches it
/// byte for byte. An unresolvable route fails the item with the resolver's
/// hints and the whole batch rolls back. `parents` holds the vault's parent
/// notes, read once for the first reference in the batch.
fn plan_ref_item(
    request: &CaptureRequest,
    parsed_item: ParsedCaptureItem,
    assignment: RefAssignment,
    parents: &OnceCell<Vec<ParentCandidate>>,
    now: NaiveDateTime,
) -> Result<(PlannedCaptureItem, Option<ref_jobs::NewJob>), CaptureError> {
    let today = now.date();
    let intent = assignment.intent;
    let queued = is_ref_queueable_verdict(assignment.verdict);
    let (relative_target, target) = match assignment.verdict {
        "in_library" | "in_intake" => match assignment.path.clone() {
            Some(relative) => (
                relative.clone(),
                request.bob_dir.join(&relative).display().to_string(),
            ),
            None => (String::new(), String::new()),
        },
        _ => (String::new(), String::new()),
    };
    // Lexical token plus source: an inline `@route` or forced `-r` is
    // explicit, a plain `@@route` upgrade is global, otherwise the default
    // inbox. The planning layer resolves the token to its canonical route.
    let token = parsed_item
        .parsed
        .route
        .clone()
        .unwrap_or_else(|| inbox_route().to_string());
    let source = parsed_item
        .ref_source
        .unwrap_or(crate::native::capture_language::RefParentSource::Default);
    let parents = parents
        .get_or_init(|| parent_notes::parent_candidates(&request.bob_dir));
    let resolved =
        parent_notes::resolve_parent_in(&request.bob_dir, parents, &token)
            .map_err(|error| CaptureError::usage(error.message()))?;
    let parent_route = resolved.route.clone();
    let parent_label = resolved.label.clone();
    let parent_kind = resolved.kind_name();
    let parent_alias = match &resolved.matched {
        parent_notes::ParentMatchKind::Alias(alias) => Some(alias.clone()),
        parent_notes::ParentMatchKind::Stem => None,
    };
    let parent_json = RefParentJson {
        route: parent_route.clone(),
        label: parent_label,
        kind: parent_kind,
        source: source.as_str(),
        alias: parent_alias,
    };
    let created = date_string(today);
    // The fallback task line holds only the URL body in the resolved
    // parent note, so the worker's fallback matches it byte for byte.
    let fallback_target = format!("{parent_route}.md");
    let fallback_task_line = format_task_line(
        &parsed_item.parsed.body,
        &created,
        Some(now),
        None,
        None,
    );
    let fallback = queued.then(|| RefFallbackJson {
        relative_target: fallback_target.clone(),
        task_line: fallback_task_line.clone(),
    });
    let listen = intent.listen;
    let video =
        intent.route_hint == crate::native::url_routing::RouteHint::Video;
    let podcast =
        intent.route_hint == crate::native::url_routing::RouteHint::Podcast;
    let audiobook =
        intent.route_hint == crate::native::url_routing::RouteHint::Audiobook;
    let listen_ignored = podcast || audiobook || video;
    // Podcast/audiobook links already provide audio; videos play in the
    // YouTube app. In each case `%l` is recorded but creates no TTS job.
    let staged = queued.then(|| ref_jobs::NewJob {
        source: "capture".to_string(),
        bob_dir: request.bob_dir.clone(),
        url: intent.original.clone(),
        cleaned_url: intent.cleaned.clone(),
        dedupe_key: intent.dedupe_key.clone(),
        display: intent.display.clone(),
        route_hint: intent.route_hint.as_str().to_string(),
        listen: listen && !listen_ignored,
        parent: Some(parent_route.clone()),
        fallback: ref_jobs::JobFallback {
            relative_target: fallback_target,
            task_line: fallback_task_line,
        },
    });
    // Unlike an explicit `ref create -L`, the shorthand never adds audio
    // to existing captures: a marked but unchanged item queues nothing
    // and carries the explicit retry command instead. `%l` on podcast,
    // audiobook, or video links is ignored on queued and unchanged items.
    let listen_hint = if listen && listen_ignored {
        Some(if audiobook {
            crate::native::highlights_ref::audible::listen_ignored_hint()
        } else if video {
            crate::native::highlights_ref::youtube::listen_ignored_hint()
                .to_string()
        } else {
            crate::native::highlights_ref::spotify::SpotifyEpisode::listen_ignored_hint(
                &intent.cleaned,
            )
        })
    } else {
        (!queued && listen).then(|| {
            listen_hint_for_unchanged(&intent.cleaned, &parent_route, source)
        })
    };
    let planned = PlannedCaptureItem {
        result: CaptureItemResult {
            existing_sase_block: None,
            task_edit: None,
            machine: None,
            inferred_route: None,
            snooze: None,
            note_pull: None,
            record_note: None,
            notebook: None,
            requirements: Vec::new(),
            task_theme: None,
            type_relocation: None,
            ok: true,
            dry_run: request.dry_run,
            routed: false,
            route: None,
            route_label: String::new(),
            relative_target,
            target,
            text: intent.original.clone(),
            task_line: String::new(),
            kind: capture_kind_label(&parsed_item.parsed.kind),
            fanout: None,
            created,
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: if queued {
                Placement::Queued
            } else {
                Placement::Unchanged
            },
            sub_bullets: Vec::new(),
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: None,
            clips: Vec::new(),
            schedule_log: None,
            block_id: None,
            day_file: None,
            block_link: None,
            pomodoro_link_placement: None,
            parent_line: None,
            parent_text: None,
            drawer: None,
            task_line_todos: Default::default(),
            marks: Vec::new(),
            preview_rows: Vec::new(),
            parent_status_symbol: None,
            parent_status_name: None,
            toggle_direction: None,
            previous_task_line: None,
            status_symbol: None,
            status_name: None,
            previous_status_symbol: None,
            previous_status_name: None,
            pomodoro_name: None,
            creates_pomodoro: None,
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: None,
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: None,
            pomodoro_link_action: None,
            pomodoro_link_source: None,
            pomodoro_link_destination: None,
            project_note: None,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            pomodoro_reset: None,
            dependency_update: None,
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            r#ref: Some(RefItemJson {
                url: intent.original.clone(),
                cleaned_url: intent.cleaned.clone(),
                dedupe_key: intent.dedupe_key.clone(),
                display: intent.display.clone(),
                route_hint: intent.route_hint.as_str(),
                listen,
                library: RefLibraryJson {
                    verdict: assignment.verdict,
                    path: assignment.path,
                    title: assignment.title,
                    reading_state: assignment.reading_state,
                    message: assignment.message,
                },
                parent: parent_json,
                job: None,
                fallback,
                listen_hint,
            }),
            gmail: Vec::new(),
            toggle_task_description: None,
            link_guard: None,
            dropped_dependencies: Vec::new(),
            blocks_line_updates: Vec::new(),
            minted_dependent_block_id: None,
            dependency_updates: Vec::new(),
            minted_blocker_block_id: None,
            relation_updates: Vec::new(),
            relation_cancels: Vec::new(),
            relation_completes: Vec::new(),
            relation_merge_output: Default::default(),
            transfer_move_output: Default::default(),
            linked_from_line_updates: Vec::new(),
            minted_relation_block_ids: Vec::new(),
            mirror_skipped: Vec::new(),
            list: None,
            relation_label_hides: Vec::new(),
            relation_successors: Vec::new(),
            relation_held: Vec::new(),
            relation_check: None,
            relation_groups: Vec::new(),
        },
        clip_plans: Vec::new(),
        pomodoro_refs: Vec::new(),
        task_block_refs: Vec::new(),
        project_move_landings: Vec::new(),
        req_owners: Vec::new(),
        req_closing: None,
    };
    Ok((planned, staged))
}

/// After an existing-task gesture, check a named selector against the
/// resolved destination, restore ledger agreement, and refresh the
/// preview from the D8 identity. The field is already staged.
#[allow(clippy::too_many_arguments)]
fn apply_existing_marker_after_gesture(
    task_theme_context: &mut CaptureTaskThemeContext,
    planner: &mut CaptureBatchPlanner,
    planned: &mut PlannedCaptureItem,
    block_id: &str,
    applied: ExistingTypeMarkerApplication,
    original_line: String,
    named_selector: Option<&str>,
    marker_name: &str,
    marker_literal: bool,
    skip_relocation: bool,
    now: chrono::NaiveDateTime,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<(), CaptureError> {
    planned.result.task_theme = Some(applied.summary.clone());
    planned.result.previous_task_line = Some(original_line);
    if named_selector.is_some() {
        let resolved = planned
            .result
            .pomodoro_link_destination
            .as_ref()
            .and_then(|destination| destination.name.as_deref())
            .or(planned.result.pomodoro_name.as_deref())
            .map(str::to_string);
        task_theme_context.validate_type_marker_agreement(
            marker_name,
            marker_literal,
            resolved.as_deref(),
        )?;
        let destination_is_new = planned
            .result
            .pomodoro_link_destination
            .as_ref()
            .is_some_and(|destination| destination.role == Some("created"));
        // R2: the marker sets X first, then a disagreeing named destination
        // merges. Stage the rename before D8, which then sees agreement.
        if let Some(before) = resolved
            && let Some(merge) = task_theme_context.merge_named_destination(
                planner,
                block_id,
                &before,
                destination_is_new,
                &applied.type_key,
                &applied.type_name,
                warnings,
            )?
        {
            planned.result.pomodoro_name = Some(merge.after.clone());
            if let Some(destination) =
                planned.result.pomodoro_link_destination.as_mut()
            {
                destination.name = Some(merge.after.clone());
                destination.merged = Some(super::batch::MergedPomodoro {
                    before: merge.before.clone(),
                    after: merge.after.clone(),
                    added: vec![merge.added.clone()],
                });
            }
            merge.pin_refs(&mut planned.pomodoro_refs);
        }
    }
    if skip_relocation {
        return Ok(());
    }
    let Some(relocation) = task_theme_context.relocate_for_retype(
        planner,
        &applied.task_path,
        block_id,
        &applied.type_key,
        &applied.type_name,
        now,
        &mut planned.pomodoro_refs,
        warnings,
    )?
    else {
        return Ok(());
    };
    planned.result.pomodoro_name = Some(relocation.json.to.clone());
    if relocation.dest_created {
        planned.result.creates_pomodoro = Some(true);
    }
    if let Some(destination) = planned.result.pomodoro_link_destination.as_mut()
    {
        destination.name = Some(relocation.json.to.clone());
        destination.line = relocation.dest_after.saturating_add(1);
        if relocation.dest_created {
            destination.role = Some("created");
        }
    }
    planned.result.type_relocation = Some(relocation.json);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_capture_item(
    request: &CaptureRequest,
    mut parsed_item: ParsedCaptureItem,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    roll_seed: u64,
    planner: &mut CaptureBatchPlanner,
    task_settings: &note_tasks::NoteTaskSettings,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut ClipSnapshot,
    warnings: &mut Vec<CaptureWarning>,
    dependency_ctx: &mut DependencyContext,
    config_path: Option<&Path>,
    record_context: &mut super::super::capture_record::CaptureRecordContext,
    notebook_policy: &mut super::super::capture_language::NotebookRoutePolicy,
    task_theme_context: &mut CaptureTaskThemeContext,
    earlier_items: &[PlannedCaptureItem],
    project_moves: &[ProjectMoveLanding],
    task_tag_catalog: &crate::native::task_tags::TaskTagCatalog,
    recorded_past_windows: &[(i64, i64)],
    draft_locally_referenced: bool,
    forward_blocked: bool,
    project_rows: &mut ProjectRowPlan,
    preview_marks: &mut PreviewMarks,
) -> Result<PlannedCaptureItem, CaptureError> {
    // Like `%z`, fresh new-task `:` links reuse ordinary task construction.
    // `%f` has no Today link by design, so `@route:id` becomes `@route^id`.
    if let Some(fresh) = parsed_item.parsed.fresh.as_ref()
        && let CaptureKind::Pomodoro {
            block_id,
            pomodoro_name,
            start,
            close,
            ..
        } = &parsed_item.parsed.kind
        && !parsed_item.parsed.body.trim().is_empty()
    {
        if let Some(message) =
            crate::native::freshness::fresh_policy::reject_link_modifiers(
                fresh.token(),
                start.is_some(),
                close.is_some(),
                pomodoro_name.is_some(),
            )
        {
            return Err(CaptureError::usage(message));
        }
        parsed_item.parsed.kind = CaptureKind::TaskWithBlockId {
            block_id: block_id.clone(),
        };
    }
    let intent = parsed_item.parsed.snooze.clone();
    let clock = intent
        .as_ref()
        .map(|_| super::snooze::clock(now))
        .transpose()?;
    let when = match (intent.as_ref(), clock) {
        (Some(intent), Some(clock)) if !intent.drop => {
            Some(super::snooze::resolve_time(&intent.raw, clock)?)
        }
        _ => None,
    };
    if intent.is_some() {
        if let CaptureKind::PomodoroLink { block_id, .. } =
            &parsed_item.parsed.kind
        {
            if let Some(route) = parsed_item.parsed.route.as_deref() {
                if let Some(error) = album_task_home_refusal(
                    &request.bob_dir,
                    record_context.policy(),
                    route,
                ) {
                    return Err(error);
                }
                if let Some(error) = bank_task_home_refusal(route) {
                    return Err(error);
                }
                if let Some(error) = root_task_home_refusal(route) {
                    return Err(error);
                }
                if let Some(error) =
                    prose_task_home_refusal(&request.bob_dir, route)
                {
                    return Err(error);
                }
            }
            return super::snooze::plan_existing(
                request,
                &parsed_item.parsed,
                block_id,
                clock.expect("snooze clock"),
                when.as_ref(),
                planner,
                dependency_ctx,
                task_theme_context,
                warnings,
            );
        }
        // Reuse ordinary task construction, including children, typing and ID
        // collisions. Commitment happens in plan_add, with no intermediate link.
        if let CaptureKind::Pomodoro { block_id, .. } = &parsed_item.parsed.kind
        {
            parsed_item.parsed.kind = CaptureKind::TaskWithBlockId {
                block_id: block_id.clone(),
            };
        }
    }
    let link_now = intent.is_none()
        && matches!(
            parsed_item.parsed.kind,
            CaptureKind::PomodoroLink { close: None, .. }
        );
    let sase_plus_target =
        resolved_plus_target_identity(request, &parsed_item.parsed);
    let mut planned = plan_capture_item_inner(
        request,
        parsed_item,
        now,
        today,
        roll_seed,
        planner,
        task_settings,
        clip_reservations,
        clip_snapshot,
        warnings,
        dependency_ctx,
        config_path,
        record_context,
        notebook_policy,
        task_theme_context,
        earlier_items,
        project_moves,
        task_tag_catalog,
        recorded_past_windows,
        draft_locally_referenced,
        forward_blocked,
        project_rows,
        preview_marks,
    )?;
    if let (Some(clock), Some(when)) = (clock, when.as_ref()) {
        super::snooze::add_to_item(
            request,
            &mut planned,
            clock,
            when,
            planner,
            dependency_ctx,
            task_theme_context,
            warnings,
        )?;
    } else if link_now {
        super::snooze::finish_link_now(
            request,
            &mut planned,
            planner,
            dependency_ctx,
        )?;
    }
    if request.dry_run
        && let Some((route, block_id)) = sase_plus_target.as_ref()
        && planned.result.ok
    {
        let resolved_route = planned
            .result
            .route
            .as_deref()
            .unwrap_or(route.as_str())
            .to_string();
        let target =
            request.bob_dir.join(relative_target(Some(&resolved_route)));
        attach_dry_run_sase_context(
            planner,
            &target,
            &resolved_route,
            block_id,
            task_settings,
            &mut planned.result,
        );
    }
    Ok(planned)
}

fn resolved_plus_target_identity(
    request: &CaptureRequest,
    parsed: &ParsedCaptureText,
) -> Option<(String, String)> {
    let route = parsed.route.as_deref()?;
    match &parsed.kind {
        CaptureKind::TaskToggle {
            block_id,
            intent: capture_language::TaskToggleIntent::EnsureNext,
        }
        | CaptureKind::TaskTag { block_id }
        | CaptureKind::TaskSaseBlock { block_id } => {
            Some((route.to_string(), block_id.clone()))
        }
        CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId(block_id),
            ..
        } if request.forced_sub_bullet_target.is_none() => {
            Some((route.to_string(), block_id.clone()))
        }
        _ => {
            let target = relationship_only_existing_owner(parsed)?;
            match (target.route.as_deref(), target.block_id.as_deref()) {
                (Some(r), Some(b)) => Some((r.to_string(), b.to_string())),
                _ => None,
            }
        }
    }
}

fn attach_dry_run_sase_context(
    planner: &CaptureBatchPlanner,
    target: &Path,
    route: &str,
    block_id: &str,
    task_settings: &note_tasks::NoteTaskSettings,
    result: &mut CaptureItemResult,
) {
    let absent = crate::native::note_tasks::sase_blocks::SaseBlock::Absent;
    let record = planner
        .loaded_texts(target)
        .map(|(original, _)| {
            let scan = note_tasks::scan(&original, task_settings);
            match scan.by_block_id(block_id) {
                note_tasks::BlockIdLookup::Found(task) => {
                    scan.sase_block(task.line_index).into()
                }
                _ => (&absent).into(),
            }
        })
        .unwrap_or_else(|| (&absent).into());
    result.existing_sase_block = Some(record);
    result.inferred_route = Some(route.to_string());
}

/// A staged `%o:<tag>` and recipe edit of one open `@route+id` task.
struct ExistingTaskEdit {
    target: PathBuf,
    relative_target: String,
    route: String,
    block_id: String,
    previous_task_line: String,
    task_line: String,
    /// Tags the edit added; one already on the task is not listed.
    added_tags: Vec<String>,
    /// What happened to the recipe, or `None` when the draft names none.
    sase_block: Option<&'static str>,
    changed: bool,
    summary: String,
    refs: Vec<TaskBlockRef>,
}

impl ExistingTaskEdit {
    /// The result of an item that makes only this edit.
    fn into_item(
        self,
        request: &CaptureRequest,
        kind: &'static str,
        fanout: Option<capture_language::FanoutContext>,
        today: NaiveDate,
    ) -> PlannedCaptureItem {
        let mut result = CaptureItemResult::default();
        result.ok = true;
        result.dry_run = request.dry_run;
        result.routed = true;
        result.route_label = route_label(&self.route);
        result.route = Some(self.route);
        result.relative_target = self.relative_target;
        result.target = self.target.display().to_string();
        result.text = self.summary;
        result.task_line = self.task_line;
        result.kind = kind;
        result.fanout = fanout;
        result.created = date_string(today);
        result.placement = if self.changed {
            Placement::Updated
        } else {
            Placement::Unchanged
        };
        result.block_id = Some(self.block_id);
        result.previous_task_line = Some(self.previous_task_line);
        PlannedCaptureItem {
            result,
            clip_plans: Vec::new(),
            pomodoro_refs: Vec::new(),
            task_block_refs: self.refs,
            project_move_landings: Vec::new(),
            req_owners: Vec::new(),
            req_closing: None,
        }
    }

    /// Report this edit on the notes item that made it.
    fn attach_to_notes(
        mut self,
        planned: &mut PlannedCaptureItem,
        planner: &mut CaptureBatchPlanner,
        task_settings: &note_tasks::NoteTaskSettings,
    ) -> Result<(), CaptureError> {
        // The notes and their relationships can move the task after this
        // edit. Task blocks group by line, so every ref names the final one.
        let contents = planner.read_existing(&self.target)?;
        let line = note_tasks::scan(&contents, task_settings)
            .lookup_capture_task(&self.route, &self.block_id)
            .map(|task| task.line_index)
            .ok();
        for note in &mut planned.task_block_refs {
            if note.role != TaskBlockRole::SubBullet
                || note.target != self.target
                || note.block_id.as_ref() != Some(&self.block_id)
            {
                continue;
            }
            note.line = line.unwrap_or(note.line);
            for edit in &mut self.refs {
                edit.line = note.line;
            }
        }
        self.refs.append(&mut planned.task_block_refs);
        planned.task_block_refs = self.refs;
        planned.result.previous_task_line = Some(self.previous_task_line);
        planned.result.task_edit = Some(TaskEditJson {
            summary: self.summary,
            added_tags: self.added_tags,
            sase_block: self.sase_block,
        });
        Ok(())
    }
}

/// Stage the draft's tags and recipe on the open task `@route+block_id`.
/// The marker-only planners stop here; a notes item then files its notes on
/// the edited text.
#[allow(clippy::too_many_arguments)]
fn edit_existing_task(
    request: &CaptureRequest,
    parsed: &ParsedCaptureText,
    route: &str,
    block_id: &str,
    planner: &mut CaptureBatchPlanner,
    task_settings: &note_tasks::NoteTaskSettings,
    catalog: &crate::native::task_tags::TaskTagCatalog,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<ExistingTaskEdit, CaptureError> {
    let edits_sase = !parsed.sase_block.is_no_edit();
    let (closed_verb, closed_code) = if edits_sase {
        ("edit SASE block on", "task_sase_block_closed")
    } else {
        ("tag", "task_tag_closed")
    };
    let open = planner.lookup_open_plus_task(
        &request.bob_dir,
        route,
        block_id,
        task_settings,
        closed_verb,
        closed_code,
        edits_sase,
    )?;
    let target_label = format!("@{route}+{block_id}");
    let relative_target = open.relative.to_string_lossy().into_owned();
    let task_ref = |line, role| TaskBlockRef {
        target: open.target.clone(),
        relative_target: relative_target.clone(),
        route: route.to_string(),
        line,
        block_id: Some(block_id.to_string()),
        role,
    };
    let (tag_edit, edit) = if edits_sase {
        if parsed.sase_block.clear().is_some() {
            refuse_machine_clear(
                parsed,
                &open,
                route,
                block_id,
                planner,
                task_settings,
            )?;
        }
        let (tag_edit, sase_changed, task_line, line, preloaded) = planner
            .apply_existing_task_tag_and_sase(
                &open.target,
                route,
                block_id,
                request.dry_run,
                task_settings,
                &parsed.task_tags,
                catalog,
                &parsed.sase_block,
            )?;
        let mut refs = Vec::new();
        if tag_edit.changed {
            refs.push(task_ref(line, TaskBlockRole::TagEdited));
        }
        refs.push(task_ref(line, TaskBlockRole::SaseBlockEdited));
        let edit = ExistingTaskEdit {
            summary: existing_sase_summary(
                request.dry_run,
                &target_label,
                &tag_edit.changed_tags,
                &parsed.sase_block,
                sase_changed,
                preloaded,
            ),
            sase_block: Some(if preloaded {
                "preloaded"
            } else if !sase_changed {
                "unchanged"
            } else if parsed.sase_block.clear().is_some() {
                "removed"
            } else {
                "updated"
            }),
            changed: tag_edit.changed || sase_changed,
            added_tags: tag_edit.changed_tags.clone(),
            task_line,
            refs,
            relative_target,
            route: route.to_string(),
            block_id: block_id.to_string(),
            previous_task_line: open.previous_task_line,
            target: open.target,
        };
        (tag_edit, edit)
    } else {
        let tag_edit = planner.apply_guarded_task_line_tags(
            &open.target,
            route,
            block_id,
            task_settings,
            &parsed.task_tags,
            catalog,
        )?;
        let added = tag_edit.changed_tags.join(", ");
        let edit = ExistingTaskEdit {
            summary: if added.is_empty() {
                format!("`{target_label}` already has the requested task tags")
            } else if request.dry_run {
                format!("would add {added} to `{target_label}`")
            } else {
                format!("added {added} to `{target_label}`")
            },
            sase_block: None,
            changed: tag_edit.changed,
            added_tags: tag_edit.changed_tags.clone(),
            task_line: tag_edit.current_task_line.clone(),
            refs: vec![task_ref(open.line_index, TaskBlockRole::TagEdited)],
            relative_target,
            route: route.to_string(),
            block_id: block_id.to_string(),
            previous_task_line: open.previous_task_line,
            target: open.target,
        };
        (tag_edit, edit)
    };
    if tag_edit.added_hide && matches!(open.status_symbol, '*' | '/') {
        warnings.push(CaptureWarning::Text(format!(
            "`#hide` on `{target_label}` skips daily lane review"
        )));
    }
    Ok(edit)
}

/// `%sase!` also drops the recipe's machine, so an armed task that names a
/// machine other than the default would run somewhere else.
fn refuse_machine_clear(
    parsed: &ParsedCaptureText,
    open: &super::batch::ExistingOpenTask,
    route: &str,
    block_id: &str,
    planner: &mut CaptureBatchPlanner,
    task_settings: &note_tasks::NoteTaskSettings,
) -> Result<(), CaptureError> {
    let has_agent_tag = parsed.task_tags.iter().any(|tag| {
        tag.name
            .as_str()
            .eq_ignore_ascii_case(crate::native::task_tags::AGENT)
    }) || open
        .previous_task_line
        .split_whitespace()
        .any(|word| word.eq_ignore_ascii_case("#agent"));
    if !has_agent_tag {
        return Ok(());
    }
    let contents = planner.read_existing(&open.target)?;
    let scan = note_tasks::scan(&contents, task_settings);
    let existing_machine = scan
        .lookup_capture_task(route, block_id)
        .ok()
        .and_then(|task| scan.sase_block(task.line_index).machine());
    let agents = crate::native::config::load_agents_config(
        &crate::native::config::config_path(),
    )
    .ok();
    let default_machine =
        agents.as_ref().and_then(|agents| agents.writer.host());
    if let Some(machine) = existing_machine
        && !default_machine.is_some_and(|default| {
            let owner = agents
                .as_ref()
                .and_then(|agents| agents.machines.written_as(machine))
                .map_or(machine, |row| &row.name);
            default.eq_ignore_ascii_case(owner)
        })
    {
        let default = default_machine.unwrap_or("unset");
        return Err(CaptureError::usage_code(
            capture_language::sase_machine_clear_error(machine, default),
            capture_language::SASE_MACHINE_CLEAR_CODE,
        ));
    }
    Ok(())
}

/// The route and block ID an existing-task edit targets.
pub(super) fn existing_edit_target(
    parsed: &ParsedCaptureText,
) -> Result<(&str, &str), CaptureError> {
    let route = parsed.route.as_deref().ok_or_else(|| {
        CaptureError::io(
            "existing-task edit invariant failed: route is missing",
        )
    })?;
    match &parsed.kind {
        CaptureKind::TaskTag { block_id }
        | CaptureKind::TaskSaseBlock { block_id }
        | CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId(block_id),
            ..
        } => Ok((route, block_id)),
        _ => Err(CaptureError::io(
            "existing-task edit invariant failed: target is missing",
        )),
    }
}

fn reject_existing_sase_mix(
    request: &CaptureRequest,
    parsed: &ParsedCaptureText,
) -> Result<(), CaptureError> {
    let tags_ok = parsed.task_tags.len() <= 1
        && parsed.task_tags.iter().all(|tag| {
            tag.name
                .as_str()
                .eq_ignore_ascii_case(crate::native::task_tags::AGENT)
        });
    if request.forced_sub_bullet_target.is_some()
        || request.forced_drawer.is_some()
        || request.forced_clip.is_some()
        || parsed.type_marker.is_some()
        || parsed.merge_in.is_some()
        || parsed.snooze.is_some()
        || !parsed.body.trim().is_empty()
        || !parsed.sub_bullets.is_empty()
        || !parsed.dependencies.is_empty()
        || !parsed.blocked_tasks.is_empty()
        || !parsed.relations.is_empty()
        || parsed.scheduled_offset.is_some()
        || parsed.priority_level.is_some()
        || parsed.fresh.is_some()
        || !tags_ok
    {
        return Err(CaptureError::usage_code(
            capture_language::existing_task_sase_mix_error(),
            capture_language::UNSUPPORTED_SASE_BLOCK_CODE,
        ));
    }
    Ok(())
}

fn existing_sase_summary(
    dry_run: bool,
    target_label: &str,
    changed_tags: &[String],
    sase_intent: &capture_language::SaseBlockIntent,
    sase_changed: bool,
    preloaded: bool,
) -> String {
    let tag_part = (!changed_tags.is_empty()).then(|| changed_tags.join(", "));
    let sase_part = match sase_intent {
        capture_language::SaseBlockIntent::Clear(_) => {
            if sase_changed {
                if dry_run {
                    "remove SASE block".to_string()
                } else {
                    "removed SASE block".to_string()
                }
            } else {
                String::new()
            }
        }
        capture_language::SaseBlockIntent::Set(_) => {
            if preloaded {
                "preload SASE block".to_string()
            } else if sase_changed {
                if dry_run {
                    "update SASE block".to_string()
                } else {
                    "updated SASE block".to_string()
                }
            } else {
                String::new()
            }
        }
        capture_language::SaseBlockIntent::NoEdit => String::new(),
    };
    match (tag_part, !sase_part.is_empty()) {
        (Some(tags), true) => {
            if dry_run {
                format!("would add {tags} and {sase_part} on `{target_label}`")
            } else {
                format!("added {tags} and {sase_part} on `{target_label}`")
            }
        }
        (Some(tags), false) => {
            if dry_run {
                format!("would add {tags} to `{target_label}`")
            } else {
                format!("added {tags} to `{target_label}`")
            }
        }
        (None, true) => {
            if dry_run {
                format!("would {sase_part} on `{target_label}`")
            } else {
                format!("{sase_part} on `{target_label}`")
            }
        }
        (None, false) => match sase_intent {
            capture_language::SaseBlockIntent::Clear(_) => {
                format!("`{target_label}` has no SASE block to remove")
            }
            capture_language::SaseBlockIntent::Set(_) => {
                format!("`{target_label}` already has the requested SASE block")
            }
            capture_language::SaseBlockIntent::NoEdit => {
                format!("`{target_label}` is unchanged")
            }
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_capture_item_inner(
    request: &CaptureRequest,
    mut parsed_item: ParsedCaptureItem,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    roll_seed: u64,
    planner: &mut CaptureBatchPlanner,
    task_settings: &note_tasks::NoteTaskSettings,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut ClipSnapshot,
    warnings: &mut Vec<CaptureWarning>,
    dependency_ctx: &mut DependencyContext,
    config_path: Option<&Path>,
    record_context: &mut super::super::capture_record::CaptureRecordContext,
    notebook_policy: &mut super::super::capture_language::NotebookRoutePolicy,
    task_theme_context: &mut CaptureTaskThemeContext,
    earlier_items: &[PlannedCaptureItem],
    project_moves: &[ProjectMoveLanding],
    task_tag_catalog: &crate::native::task_tags::TaskTagCatalog,
    recorded_past_windows: &[(i64, i64)],
    draft_locally_referenced: bool,
    forward_blocked: bool,
    project_rows: &mut ProjectRowPlan,
    preview_marks: &mut PreviewMarks,
) -> Result<PlannedCaptureItem, CaptureError> {
    // Albums never host tasks: an inline `@route` naming an album refuses
    // before the item stages anything, leaving files unchanged. Record,
    // notebook, transfer, ref, project-note, and note-pull items own
    // their destinations elsewhere.
    //
    // `now` is already wall-clock time in Bob's configured zone; notebook
    // and project-note stamps resolve their offset in that same zone so
    // UTC-clock hosts do not stamp `+0000`.
    //
    let timezone = crate::native::day_timezone().ok().flatten();
    // Fresh-task eligibility: `%f` / `%f0` create exactly one ordinary new
    // task. Refuse every other writer with the policy's copy before any
    // staging, so a later item's failure still leaves the batch unwritten.
    if let Some(fresh) = parsed_item.parsed.fresh.clone() {
        let fresh_token = fresh.token().to_string();
        if let Some(message) =
            crate::native::freshness::fresh_policy::reject_shape(
                &parsed_item.parsed,
                &fresh_token,
            )
        {
            return Err(CaptureError::usage(message));
        }
        if let Some(message) =
            crate::native::freshness::fresh_policy::reject_scope(
                parsed_item.parsed.route.as_deref(),
                &parsed_item.parsed.body,
                &fresh_token,
            )
        {
            return Err(CaptureError::usage(message));
        }
        if fresh.ready {
            let has_star = !parsed_item.parsed.blocked_tasks.is_empty();
            if let Some(message) =
                crate::native::freshness::fresh_policy::reject_ready_promotion(
                    has_star,
                )
            {
                return Err(CaptureError::usage(message));
            }
        }
    }
    // Task-tag splice: each `%o:<tag>` writes its canonical tag (`#off`,
    // `#agent`) after the new task's text in typed order, byte-identical to
    // a typed trailing tag. For each tag in turn: refuse an ineligible
    // shape, refuse a duplicate or conflicting tag already on the owning
    // line (as the vault reads it), then rewrite the body once, so every
    // downstream writer, body-dependent freshness check, and the next tag's
    // check see the typed-tag text. An agent's own `%o:agent` refuses later
    // with every other added request tag (`agent_tags`).
    //
    // On an explicit `@route+id` target the tags go on that task instead,
    // alone or beside the notes the item files there. `--clip` files notes
    // like a header `%c`, so it turns a marker-only edit into that form.
    if let Some(clip) = request.forced_clip.as_ref()
        && request.forced_sub_bullet_target.is_none()
        && request.forced_drawer.is_none()
        && let CaptureKind::TaskTag { block_id }
        | CaptureKind::TaskSaseBlock { block_id } = &parsed_item.parsed.kind
    {
        parsed_item.parsed.kind = CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId(block_id.clone()),
            section: None,
        };
        parsed_item.parsed.clip = Some(clip.clone());
    }
    let task_tags = parsed_item.parsed.task_tags.clone();
    let edits_beside_notes = (!task_tags.is_empty()
        || !parsed_item.parsed.sase_block.is_no_edit())
        && crate::native::task_tag_policy::files_notes_on_existing_task(
            &parsed_item.parsed,
        );
    let existing_task_tag = edits_beside_notes
        || matches!(
            parsed_item.parsed.kind,
            CaptureKind::TaskTag { .. } | CaptureKind::TaskSaseBlock { .. }
        );
    if matches!(parsed_item.parsed.kind, CaptureKind::TaskSaseBlock { .. })
        && (request.forced_sub_bullet_target.is_some()
            || request.forced_drawer.is_some()
            || request.forced_clip.is_some())
    {
        return Err(CaptureError::usage_code(
            capture_language::existing_task_sase_mix_error(),
            capture_language::UNSUPPORTED_SASE_BLOCK_CODE,
        ));
    }
    if !task_tags.is_empty()
        && (request.forced_sub_bullet_target.is_some()
            || request.forced_drawer.is_some())
    {
        return Err(CaptureError::usage(
            crate::native::task_tag_policy::existing_task_tag_mix_error(),
        ));
    }
    for intent in &task_tags {
        let token = intent.token();
        let Some(tag) = intent.entry(task_tag_catalog) else {
            return Err(CaptureError::usage(format!(
                "`{token}` names no task tag Bob can write"
            )));
        };
        if existing_task_tag {
            continue;
        }
        if let Some(message) = crate::native::task_tag_policy::reject_shape(
            &parsed_item.parsed,
            &token,
            tag,
        ) {
            return Err(CaptureError::usage(message));
        }
        if let Some(conflict) = crate::native::task_tag_policy::line_conflict(
            &token,
            tag,
            &parsed_item.parsed.body,
        ) {
            return Err(CaptureError::usage_code(
                conflict.message,
                conflict.code,
            ));
        }
        let trimmed = parsed_item.parsed.body.trim_end().to_string();
        parsed_item.parsed.body = format!("{trimmed} {}", tag.tag);
    }
    // Relationship-only existing-task items (bob task relate's typed
    // path) carry a resolved vault-relative stem, which may include
    // spaces, plus, Unicode, or nested directories. Album/bank home
    // guards apply to capture `@route` task homes, not to an already
    // located task.
    if is_album_guarded_task_kind(&parsed_item.parsed.kind)
        && relationship_only_existing_owner(&parsed_item.parsed).is_none()
        && let Some(route) = parsed_item.parsed.route.as_deref()
    {
        if let Some(error) = taskless_home_refusal(
            &request.bob_dir,
            record_context.policy(),
            route,
        ) {
            return Err(error);
        }
        if is_prose_guarded_task_kind(&parsed_item.parsed.kind)
            && let Some(error) =
                prose_task_home_refusal(&request.bob_dir, route)
        {
            return Err(error);
        }
    }
    let marker_only_kind = match parsed_item.parsed.kind {
        CaptureKind::TaskTag { .. } => {
            if parsed_item.parsed.type_marker.is_some() {
                return Err(CaptureError::usage(
                    crate::native::task_tag_policy::existing_task_tag_mix_error(
                    ),
                ));
            }
            Some("task_tag")
        }
        CaptureKind::TaskSaseBlock { .. } => {
            reject_existing_sase_mix(request, &parsed_item.parsed)?;
            if parsed_item.parsed.sase_block.is_no_edit() {
                return Err(CaptureError::io(
                    "sase block capture invariant failed: missing SASE edit intent",
                ));
            }
            Some("task_sase_block")
        }
        _ => None,
    };
    let edit = if marker_only_kind.is_some() || edits_beside_notes {
        let (route, block_id) = existing_edit_target(&parsed_item.parsed)?;
        Some(edit_existing_task(
            request,
            &parsed_item.parsed,
            route,
            block_id,
            planner,
            task_settings,
            task_tag_catalog,
            warnings,
        )?)
    } else {
        None
    };
    if let Some(kind) = marker_only_kind
        && let Some(edit) = edit
    {
        return Ok(edit.into_item(request, kind, parsed_item.fanout, today));
    }
    if edits_beside_notes {
        parsed_item.parsed.task_tags.clear();
        parsed_item.parsed.sase_block =
            capture_language::SaseBlockIntent::NoEdit;
    }
    let mut planned = plan_capture_item_body(
        request,
        parsed_item,
        now,
        timezone,
        today,
        roll_seed,
        planner,
        task_settings,
        clip_reservations,
        clip_snapshot,
        warnings,
        dependency_ctx,
        config_path,
        record_context,
        notebook_policy,
        task_theme_context,
        earlier_items,
        project_moves,
        recorded_past_windows,
        draft_locally_referenced,
        forward_blocked,
        project_rows,
        preview_marks,
    )?;
    if let Some(edit) = edit {
        edit.attach_to_notes(&mut planned, planner, task_settings)?;
    }
    Ok(planned)
}

/// Plan one item once its fresh, tag, and existing-task edit steps are done.
#[allow(clippy::too_many_arguments)]
fn plan_capture_item_body(
    request: &CaptureRequest,
    parsed_item: ParsedCaptureItem,
    now: chrono::NaiveDateTime,
    timezone: Option<chrono_tz::Tz>,
    today: NaiveDate,
    roll_seed: u64,
    planner: &mut CaptureBatchPlanner,
    task_settings: &note_tasks::NoteTaskSettings,
    clip_reservations: &mut capture_clip::ClipReservations,
    clip_snapshot: &mut ClipSnapshot,
    warnings: &mut Vec<CaptureWarning>,
    dependency_ctx: &mut DependencyContext,
    config_path: Option<&Path>,
    record_context: &mut super::super::capture_record::CaptureRecordContext,
    notebook_policy: &mut super::super::capture_language::NotebookRoutePolicy,
    task_theme_context: &mut CaptureTaskThemeContext,
    earlier_items: &[PlannedCaptureItem],
    project_moves: &[ProjectMoveLanding],
    recorded_past_windows: &[(i64, i64)],
    draft_locally_referenced: bool,
    forward_blocked: bool,
    project_rows: &mut ProjectRowPlan,
    preview_marks: &mut PreviewMarks,
) -> Result<PlannedCaptureItem, CaptureError> {
    let defer_pomodoro_link =
        forward_blocked && is_new_pomodoro_link_item(&parsed_item.parsed);
    if matches!(
        parsed_item.parsed.kind,
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. }
    ) {
        return plan_record_note_item(
            request,
            parsed_item,
            now,
            today,
            planner,
            clip_reservations,
            clip_snapshot,
            record_context,
            warnings,
        );
    }
    if matches!(parsed_item.parsed.kind, CaptureKind::NotebookCreate { .. }) {
        return super::notebook_create::plan_notebook_create_item(
            request,
            parsed_item,
            now,
            timezone,
            today,
            planner,
            notebook_policy,
            clip_reservations,
            clip_snapshot,
            warnings,
        );
    }
    if matches!(
        parsed_item.parsed.kind,
        CaptureKind::NotebookNote { .. } | CaptureKind::NotebookSubNote { .. }
    ) {
        return super::notebook_note::plan_notebook_note_item(
            request,
            parsed_item,
            now,
            today,
            planner,
            notebook_policy,
            clip_reservations,
            clip_snapshot,
            warnings,
        );
    }
    // Staged `>` transfers run before every other planner: a bare area or
    // project moves through `batch_move`; other destinations merge.
    if matches!(parsed_item.parsed.kind, CaptureKind::Transfer { .. }) {
        return super::transfer::plan_transfer_item(
            request,
            parsed_item,
            today,
            planner,
            record_context,
            warnings,
            dependency_ctx,
        );
    }
    super::merge_in::preflight_marker_conflicts(
        request,
        &parsed_item,
        planner,
        dependency_ctx,
    )?;
    let clip_parent_line = parsed_item.line_start;
    let clip_parent_start = parsed_item.start;
    let clip_parent_end = parsed_item.end;
    let mut parsed = parsed_item.parsed;
    let merge_in = parsed.merge_in.clone();
    let is_new_task_capture = matches!(
        &parsed.kind,
        CaptureKind::Task
            | CaptureKind::TaskWithBlockId { .. }
            | CaptureKind::Pomodoro { .. }
    );
    // A dependency-only capture updates an explicitly selected existing
    // task: no new task, empty child, link toggle, or Pomodoro action.
    // It never flows through the toggle/link planners below.
    if let Some(target) = relationship_only_existing_owner(&parsed) {
        if let Some(marker) = parsed.type_marker.clone() {
            let (route, block_id) = match &target {
                ParsedDependencyTarget {
                    route: Some(route),
                    block_id: Some(block_id),
                    ..
                } => (route.clone(), block_id.clone()),
                _ => {
                    return Err(CaptureError::io(
                        "dependency invariant failed: existing-task target without route and block ID",
                    ));
                }
            };
            let relative = relative_target(Some(&route));
            let absolute = request.bob_dir.join(&relative);
            let original_line = read_staged_task_line(
                planner,
                &request.bob_dir,
                &absolute,
                &route,
                &block_id,
            )?;
            let applied = task_theme_context.apply_type_marker_to_existing(
                planner, &absolute, &route, &block_id, &marker, warnings,
            )?;
            let mut planned = plan_dependency_only_item(
                request,
                &parsed,
                &target,
                now,
                planner,
                warnings,
                dependency_ctx,
                preview_marks,
            )?;
            apply_existing_marker_after_gesture(
                task_theme_context,
                planner,
                &mut planned,
                &block_id,
                applied,
                original_line,
                None,
                &marker.name,
                marker.literal,
                false,
                now,
                warnings,
            )?;
            return Ok(planned);
        }
        return plan_dependency_only_item(
            request,
            &parsed,
            &target,
            now,
            planner,
            warnings,
            dependency_ctx,
            preview_marks,
        );
    }
    if let CaptureKind::TaskComplete {
        raw,
        note,
        block_id,
        ..
    } = parsed.kind.clone()
    {
        return plan_task_complete_item(
            request,
            &parsed,
            &raw,
            &note,
            &block_id,
            today,
            now,
            planner,
            dependency_ctx,
            warnings,
            recorded_past_windows,
            preview_marks,
        );
    }
    if let CaptureKind::PomodoroClose { spec } = parsed.kind.clone() {
        if !parsed.blocked_tasks.is_empty() {
            return Err(CaptureError::usage(
                capture_language::close_blocked_task_error(&close_star_marker(
                    &parsed,
                )),
            ));
        }
        return plan_pomodoro_close_item(
            request,
            parsed,
            spec,
            now,
            today,
            planner,
            warnings,
            dependency_ctx,
            task_theme_context,
            clip_reservations,
            clip_snapshot,
            preview_marks,
        );
    }
    if let CaptureKind::PomodoroStart {
        spec,
        pomodoro_name,
        pomodoro_name_is_literal,
    } = parsed.kind.clone()
    {
        let mut planned = plan_pomodoro_start_item(
            request,
            parsed,
            spec,
            pomodoro_name,
            pomodoro_name_is_literal,
            now,
            today,
            planner,
            warnings,
        )?;
        if let Some(start) = planned.result.pomodoro_start.as_mut() {
            if let Some(tasks) = start.tasks.as_mut() {
                preview_marks.mark_start_tasks(tasks, planner);
            }
            preview_marks.mark_start_tasks(&mut start.dropped, planner);
        }
        return Ok(planned);
    }
    if let CaptureKind::PomodoroAdjust { spec } = parsed.kind.clone() {
        return plan_pomodoro_adjust_item(
            request, parsed, spec, now, today, planner,
        );
    }
    if let CaptureKind::PomodoroShift { spec } = parsed.kind.clone() {
        return plan_pomodoro_shift_item(
            request, parsed, spec, now, today, planner,
        );
    }
    if let CaptureKind::PomodoroSplit { spec } = parsed.kind.clone() {
        return plan_pomodoro_split_item(
            request,
            parsed,
            spec,
            now,
            today,
            planner,
            task_theme_context,
            warnings,
        );
    }
    if let CaptureKind::PomodoroMerge { spec } = parsed.kind.clone() {
        return plan_pomodoro_merge_item(
            request,
            parsed,
            spec,
            now,
            today,
            planner,
            task_theme_context,
            warnings,
        );
    }
    // Past stacks plan atomically in `plan_capture_batch`; a lone past
    // reaching the single-item planner is a batch-routing invariant
    // failure, never a user-facing refusal.
    if let CaptureKind::PomodoroPast { .. } = parsed.kind {
        return Err(CaptureError::io(
            "record past invariant failed: past must be planned via batch"
                .to_string(),
        ));
    }
    if let Some(target) = request.forced_sub_bullet_target.as_ref() {
        parsed.kind = CaptureKind::SubBullet {
            target: target.clone(),
            section: None,
        };
        if let Some(message) = capture_language::not_applicable_error(&parsed) {
            return Err(CaptureError::usage_code(
                message,
                "type_marker_not_applicable",
            ));
        }
        // A forced sub-bullet parent owns the item's modifiers like an
        // explicit marker does; a picker-ref target cannot.
        if !parsed.dependencies.is_empty()
            || !parsed.blocked_tasks.is_empty()
            || !parsed.relations.is_empty()
        {
            match target {
                SubBulletTarget::BlockId(block_id) => {
                    let Some(route) = parsed.route.clone() else {
                        return Err(CaptureError::usage(format!(
                            "{} with --task need --route for the dependent note",
                            typed_relationship_phrase(&parsed),
                        )));
                    };
                    parsed.dependency_target = Some(ParsedDependencyTarget {
                        kind: ParsedDependencyTargetKind::ExistingTask,
                        route: Some(route),
                        block_id: Some(block_id.clone()),
                        inherited: false,
                    });
                }
                SubBulletTarget::Ref { .. } => {
                    return Err(CaptureError::usage(format!(
                        "{} cannot attach to a --task-ref picker selection",
                        typed_relationship_phrase(&parsed),
                    )));
                }
            }
        }
    }
    if let Some(title) = request.forced_drawer.as_ref() {
        match &mut parsed.kind {
            CaptureKind::SubBullet { section, .. } => {
                *section = Some(DrawerSelector {
                    text: title.clone(),
                    exact: true,
                });
            }
            _ => {
                return Err(CaptureError::usage(
                    "--drawer requires --task or --task-ref",
                ));
            }
        }
    }
    // The draft parsed as a new task; a forced target re-decides which
    // checkbox bullets are requirements (same-line form, single note, or
    // drawer).
    if request.forced_sub_bullet_target.is_some()
        || request.forced_drawer.is_some()
    {
        capture_language::req_bullets::reresolve_forced_target(
            &parsed.kind,
            &parsed.body,
            &mut parsed.sub_bullets,
        )
        .map_err(|refusal| {
            CaptureError::usage_code(refusal.message, refusal.code)
        })?;
    }
    // `--clip` injects a parent-line site only when no line of the item
    // already owns one.
    if !parsed.has_clip_site()
        && let Some(clip) = request.forced_clip.as_ref()
    {
        parsed.clip = Some(clip.clone());
        // A marker-only `@route+id` with `--clip` files clipboard notes,
        // exactly like `@route+id %c`. An explicit `!` toggle still refuses.
        if let CaptureKind::TaskToggle { block_id, intent } =
            parsed.kind.clone()
            && intent == TaskToggleIntent::EnsureNext
            && parsed.body.trim().is_empty()
            && parsed.sub_bullets.is_empty()
        {
            parsed.kind = CaptureKind::SubBullet {
                target: SubBulletTarget::BlockId(block_id),
                section: None,
            };
        }
    }
    let is_clip_note = is_clip_note_capture(&parsed, request);
    if is_clip_note {
        if let Some(offset) = parsed.scheduled_offset {
            return Err(CaptureError::usage_code(
                crate::native::capture_language::multi_note_schedule_error_for(
                    parsed.route.as_deref(),
                    offset,
                ),
                "multi_note_marker",
            ));
        }
        if let Some(level) = parsed.priority_level {
            return Err(CaptureError::usage_code(
                crate::native::capture_language::multi_note_priority_error_for(
                    parsed.route.as_deref(),
                    level,
                ),
                "multi_note_marker",
            ));
        }
    }
    // Forced `--task`/`--route` rewrites the kind to SubBullet after
    // the first relationship-only check; empty-body owners still skip
    // the empty-bullet path.
    if let Some(target) = relationship_only_existing_owner(&parsed) {
        return plan_dependency_only_item(
            request,
            &parsed,
            &target,
            now,
            planner,
            warnings,
            dependency_ctx,
            preview_marks,
        );
    }
    if let CaptureKind::TaskToggle { block_id, intent } = &parsed.kind {
        reject_task_toggle_conflicts(&parsed, request)?;
        let route = parsed.route.as_deref().ok_or_else(|| {
            CaptureError::io(
                "task toggle capture invariant failed: route is missing",
            )
        })?;
        let created = date_string(today);
        let relative_target = relative_target(Some(route));
        let target = request.bob_dir.join(&relative_target);
        let pre_marks = preview_marks
            .title_marks_for_mutating_block_id(planner, &target, block_id);
        // Explicit `#type` retypes before the toggle so Ensure Next places
        // the Task Link by the resulting type.
        let marker_retype = if let Some(marker) = parsed.type_marker.clone() {
            let original = read_staged_task_line(
                planner,
                &request.bob_dir,
                &target,
                route,
                block_id,
            )?;
            let applied = task_theme_context.apply_type_marker_to_existing(
                planner, &target, route, block_id, &marker, warnings,
            )?;
            Some((original, applied))
        } else {
            None
        };
        let (mut note_plan, link_guard) = plan_task_toggle_capture(
            planner,
            &request.bob_dir,
            &target,
            route,
            block_id,
            *intent,
            now,
            today,
            warnings,
            dependency_ctx,
            task_theme_context,
            request.selection.clone(),
        )?;
        let pomodoro_refs = std::mem::take(&mut note_plan.pomodoro_refs);
        let has_marker = marker_retype.is_some();
        let d6_theme = None;
        let toggle = note_plan.toggle.as_ref().ok_or_else(|| {
            CaptureError::io(
                "task toggle capture invariant failed: missing toggle details",
            )
        })?;
        let link_consumed = link_guard.is_some();
        // Ensure Next places the link by the task's effective type.
        let skip_relocation =
            *intent == TaskToggleIntent::EnsureNext && link_guard.is_none();
        // An explicit `#type` retype reports its own theme and ledger move;
        // the original line (before the marker) is the previous task line.
        let (task_theme, previous_task_line) = if has_marker {
            (None, Some(toggle.previous_task_line.clone()))
        } else {
            (d6_theme, Some(toggle.previous_task_line.clone()))
        };
        let mut planned = PlannedCaptureItem {
            result: CaptureItemResult {
                existing_sase_block: None,
                task_edit: None,
                machine: None,
                inferred_route: None,
                snooze: None,
                note_pull: None,
                record_note: None,
                notebook: None,
                requirements: Vec::new(),
                ok: true,
                dry_run: request.dry_run,
                routed: true,
                route: Some(route.to_string()),
                route_label: route_label(route),
                relative_target: relative_target.to_string_lossy().into_owned(),
                target: target.display().to_string(),
                text: String::new(),
                task_line: toggle.task_line.clone(),
                task_theme,
                type_relocation: None,
                kind: capture_kind_label(&parsed.kind),
                fanout: None,
                created,
                scheduled: None,
                priority: None,
                priority_label: None,
                fresh: None,
                fresh_lane: None,
                placement: note_plan.placement,
                sub_bullets: Vec::new(),
                notes: Vec::new(),
                drawers: Vec::new(),
                clip: None,
                clips: Vec::new(),
                schedule_log: toggle.schedule_log.clone(),
                block_id: Some(toggle.block_id.clone()),
                day_file: (!link_consumed || toggle.removed_pomodoro_links > 0)
                    .then(|| toggle.day_file.clone()),
                block_link: (!link_consumed).then(|| toggle.block_link.clone()),
                pomodoro_link_placement: toggle.pomodoro_link_placement,
                parent_line: None,
                parent_text: None,
                drawer: None,
                task_line_todos: Default::default(),
                marks: pre_marks,
                preview_rows: Vec::new(),
                parent_status_symbol: None,
                parent_status_name: None,
                toggle_direction: (!link_consumed)
                    .then(|| toggle.direction.label()),
                previous_task_line,
                status_symbol: Some(toggle.status_symbol),
                status_name: Some(toggle.status_name.clone()),
                previous_status_symbol: Some(toggle.previous_status_symbol),
                previous_status_name: Some(toggle.previous_status_name.clone()),
                pomodoro_name: toggle.pomodoro_name.clone(),
                creates_pomodoro: (!link_consumed)
                    .then_some(toggle.creates_pomodoro),
                pomodoro_already_linked: (!link_consumed)
                    .then_some(toggle.pomodoro_already_linked),
                removed_pomodoro_links: Some(toggle.removed_pomodoro_links),
                removed_scheduled: toggle.removed_scheduled.clone(),
                pomodoro_selector_unused: (!link_consumed)
                    .then_some(toggle.pomodoro_selector_unused),
                toggle_behavior: toggle.toggle_behavior,
                status_changed: toggle.status_changed,
                pomodoro_link_action: toggle.pomodoro_link_action,
                pomodoro_link_source: toggle.pomodoro_link_source.clone(),
                pomodoro_link_destination: toggle
                    .pomodoro_link_destination
                    .clone(),
                project_note: None,
                pomodoro_start: None,
                pomodoro_adjust: None,
                pomodoro_shift: None,
                pomodoro_split: None,
                pomodoro_merge: None,
                pomodoro_close: None,
                pomodoro_past: None,
                pomodoro_reset: None,
                dependency_update: None,
                consumed_links: Vec::new(),
                task_complete: None,
                took: None,
                past_record: None,
                toggle_task_description: Some(toggle.task_description.clone()),
                r#ref: None,
                gmail: Vec::new(),
                link_guard,
                dropped_dependencies: toggle.dropped_dependencies.clone(),
                blocks_line_updates: toggle.blocks_updates.clone(),
                minted_dependent_block_id: None,
                dependency_updates: Vec::new(),
                minted_blocker_block_id: None,
                relation_updates: Vec::new(),
                relation_cancels: Vec::new(),
                relation_completes: Vec::new(),
                relation_merge_output: Default::default(),
                transfer_move_output: Default::default(),
                linked_from_line_updates: Vec::new(),
                minted_relation_block_ids: Vec::new(),
                mirror_skipped: Vec::new(),
                list: None,
                relation_label_hides: Vec::new(),
                relation_successors: toggle.relation.successors.clone(),
                relation_held: toggle.relation.held.clone(),
                relation_check: toggle.relation.check,
                relation_groups: toggle.relation.groups.clone(),
            },
            clip_plans: Vec::new(),
            pomodoro_refs,
            task_block_refs: toggle
                .task_block_ref
                .clone()
                .into_iter()
                .chain(toggle.relation.task_block_refs.iter().cloned())
                .collect(),
            project_move_landings: Vec::new(),
            req_owners: Vec::new(),
            req_closing: None,
        };
        if let Some((original, applied)) = marker_retype {
            let marker = parsed.type_marker.as_ref().ok_or_else(|| {
                CaptureError::io(
                    "task toggle capture invariant failed: type marker missing after retype",
                )
            })?;
            apply_existing_marker_after_gesture(
                task_theme_context,
                planner,
                &mut planned,
                block_id,
                applied,
                original,
                None,
                &marker.name,
                marker.literal,
                skip_relocation,
                now,
                warnings,
            )?;
        }
        return Ok(planned);
    }
    if let CaptureKind::PomodoroLink {
        block_id,
        pomodoro_name,
        pomodoro_name_is_literal,
        start,
        close,
        ..
    } = &parsed.kind.clone()
    {
        if let Some(close_spec) = close.clone() {
            return plan_pomodoro_close_link_item(
                request,
                parsed,
                now,
                today,
                planner,
                warnings,
                block_id,
                close_spec,
                dependency_ctx,
                task_theme_context,
                preview_marks,
            );
        }
        reject_pomodoro_link_conflicts(&parsed, request)?;
        let route = parsed.route.as_deref().ok_or_else(|| {
            CaptureError::io(
                "pomodoro link capture invariant failed: route is missing",
            )
        })?;
        let target = request.bob_dir.join(relative_target(Some(route)));
        let pre_marks = preview_marks
            .title_marks_for_mutating_block_id(planner, &target, block_id);
        let ledger_target = match pomodoro_name.as_deref() {
            Some(name) if *pomodoro_name_is_literal => {
                capture_task_toggle::PomodoroLinkTarget::LiteralName(name)
            }
            Some(name) => capture_task_toggle::PomodoroLinkTarget::Named(name),
            None => capture_task_toggle::PomodoroLinkTarget::Implicit,
        };
        // Explicit `#type` retypes before the link so bare placement uses the
        // new type; the marker replaces the named-capture retype.
        let marker_retype = if let Some(marker) = parsed.type_marker.clone() {
            let original = read_staged_task_line(
                planner,
                &request.bob_dir,
                &target,
                route,
                block_id,
            )?;
            let applied = task_theme_context.apply_type_marker_to_existing(
                planner, &target, route, block_id, &marker, warnings,
            )?;
            Some((original, applied))
        } else {
            None
        };
        let mut planned = plan_existing_task_pomodoro_link_item(
            planner,
            &request.bob_dir,
            request.dry_run,
            &target,
            route,
            block_id,
            ledger_target,
            start.as_ref(),
            now,
            today,
            warnings,
            dependency_ctx,
            Some(task_theme_context),
            marker_retype.is_some(),
        )?;
        planned.result.marks = pre_marks;
        let marker_retype_applied = marker_retype.is_some();
        if let Some((original, applied)) = marker_retype {
            let marker = parsed.type_marker.as_ref().ok_or_else(|| {
                CaptureError::io(
                    "pomodoro link capture invariant failed: type marker missing after retype",
                )
            })?;
            apply_existing_marker_after_gesture(
                task_theme_context,
                planner,
                &mut planned,
                block_id,
                applied,
                original,
                pomodoro_name.as_deref(),
                &marker.name,
                marker.literal,
                false,
                now,
                warnings,
            )?;
        }
        // This capture-only boundary keeps `bob ref today` on the shared
        // link planner's explicit never-deliberate path.
        if !marker_retype_applied
            && pomodoro_name.is_some()
            && planned.result.link_guard.is_none()
        {
            let previous_task_line = planned
                .result
                .previous_task_line
                .as_deref()
                .ok_or_else(|| {
                    CaptureError::io(
                        "pomodoro link capture invariant failed: missing previous task line",
                    )
                })?;
            let resolved_name = planned
                .result
                .pomodoro_link_destination
                .as_ref()
                .and_then(|destination| destination.name.as_deref());
            // A10: the shared link planner already landed once inside;
            // a destination it created (or an earlier batch item did)
            // retypes instead of merging.
            let destination_is_new = planned
                .result
                .pomodoro_link_destination
                .as_ref()
                .is_some_and(|destination| destination.role == Some("created"));
            if let Some(mut applied) = task_theme_context.apply_existing_task(
                planner,
                &target,
                route,
                block_id,
                previous_task_line,
                resolved_name,
                pomodoro_name.as_deref(),
                destination_is_new,
                planned.result.pomodoro_start.is_some(),
                warnings,
            )? {
                if let Some(clock) = applied.clock.take() {
                    super::meet_event_run::apply_landing_finish(
                        clock,
                        planned.result.pomodoro_start.as_mut(),
                        planned.result.pomodoro_link_destination.as_mut(),
                        warnings,
                    );
                }
                planned.result.task_line = applied.task_line.clone();
                if let Some(theme) = applied.theme {
                    planned.result.task_theme = Some(theme);
                }
                if let Some(merge) = applied.merge
                    && let Some(destination) =
                        planned.result.pomodoro_link_destination.as_mut()
                {
                    destination.name = Some(merge.after.clone());
                    destination.merged = Some(super::batch::MergedPomodoro {
                        before: merge.before,
                        after: merge.after,
                        added: vec![merge.added],
                    });
                }
            }
        }
        plan_link_note_bullets(
            request,
            &parsed,
            parsed_item.index,
            block_id,
            now,
            today,
            planner,
            task_settings,
            warnings,
            record_context,
            dependency_ctx,
            task_theme_context,
            &mut planned,
            MultiNoteClip {
                snapshot: clip_snapshot,
                reservations: clip_reservations,
                parent_line: clip_parent_line,
                parent_start: clip_parent_start,
                parent_end: clip_parent_end,
            },
            preview_marks,
        )?;
        return Ok(planned);
    }
    if matches!(parsed.kind, CaptureKind::ProjectNote { .. }) {
        return plan_project_note_item(
            request,
            parsed,
            now,
            timezone,
            today,
            roll_seed,
            parsed_item.index,
            planner,
            task_theme_context,
            warnings,
            dependency_ctx,
            clip_reservations,
            clip_snapshot,
            clip_parent_line,
            clip_parent_start,
            clip_parent_end,
            project_rows,
            preview_marks,
        );
    }
    if matches!(parsed.kind, CaptureKind::NotePull { .. }) {
        let (earlier_keys, earlier_block_ids) =
            note_pull_earlier_ownership(earlier_items);
        let move_map = super::task_complete::build_note_pull_move_map(
            earlier_items,
            project_moves,
            &request.bob_dir,
        );
        return plan_note_pull_item(
            request,
            parsed,
            today,
            planner,
            dependency_ctx,
            task_theme_context,
            warnings,
            parsed_item.index,
            &earlier_keys,
            &earlier_block_ids,
            &move_map,
        );
    }
    let created = date_string(today);
    let priority = match parsed.priority_level {
        Some(number) => Some(resolve_priority(
            number,
            parsed.scheduled_offset,
            item_roll_seed(roll_seed, parsed_item.index),
            config_path,
        )?),
        None => None,
    };
    let priority_field = priority
        .as_ref()
        .map(|resolved| (resolved.name.as_str(), resolved.value.as_str()));
    let schedule_log_reason = priority.as_ref().and_then(|resolved| {
        resolved.rolled_offset.map(|rolled_days| {
            capture_schedule_log::priority_roll_reason(
                capture_schedule_log::IMPLICIT_LEVEL_LABEL,
                &resolved.label,
                rolled_days,
                resolved.min_days,
                resolved.max_days,
            )
        })
    });
    let scheduled_offset = parsed.scheduled_offset.or_else(|| {
        priority
            .as_ref()
            .and_then(|resolved| resolved.rolled_offset)
    });
    if parsed.snooze.is_some() && scheduled_offset.is_some() {
        return Err(CaptureError::usage("snooze `%z` cannot be combined with a schedule; remove %s or the scheduled priority"));
    }
    let scheduled = scheduled_offset
        .map(|offset| scheduled_date_string(today, offset))
        .transpose()?;
    // A9: reserve N's ID before the capture line is built, even when
    // `dependencies.blocks_lines` is off. Typed `^id` / `:id` win.
    // `~~` always mints N so the source's LINKS entry can name it.
    let mut minted_blocker_block_id: Option<MintedDependentBlockIdJson> = None;
    let mut minted_relation_block_ids: Vec<MintedRelationBlockIdJson> =
        Vec::new();
    let needs_new_task_id = matches!(parsed.kind, CaptureKind::Task)
        && (parsed.snooze.is_some()
            || !parsed.blocked_tasks.is_empty()
            || parsed
                .relations
                .iter()
                .any(|relation| relation.direction == RelationDirection::From)
            || parsed.merge_in.is_some()
            // A plain task another draft item references mints one
            // deterministic `^id` at birth, even when
            // `dependencies.blocks_lines` is off.
            || draft_locally_referenced);
    if needs_new_task_id {
        let dest = relative_target(parsed.route.as_deref());
        let absolute = request.bob_dir.join(&dest);
        let minted = mint_staged_block_id(
            dependency_ctx,
            planner,
            &absolute,
            &dest,
            &format!("- [ ] #task {}", parsed.body),
        )?;
        if !parsed.blocked_tasks.is_empty() {
            minted_blocker_block_id = Some(MintedDependentBlockIdJson {
                path: display_relative(&dest),
                line: 0,
                block_id: minted.clone(),
            });
        }
        if parsed
            .relations
            .iter()
            .any(|relation| relation.direction == RelationDirection::From)
        {
            minted_relation_block_ids.push(MintedRelationBlockIdJson {
                path: display_relative(&dest),
                line: 0,
                block_id: minted.clone(),
                role: MintedRelationRole::Target,
                reason: None,
            });
        }
        parsed.kind = CaptureKind::TaskWithBlockId {
            block_id: minted.clone(),
        };
        if let Some(target) = parsed.dependency_target.as_mut() {
            target.block_id = Some(minted);
        }
    }
    let fresh_base: Option<&str> =
        parsed
            .fresh
            .as_ref()
            .map(|fresh| if fresh.ready { " " } else { "*" });
    let mut capture_line = match &parsed.kind {
        CaptureKind::Task => format_task_line_with_status(
            fresh_base.unwrap_or(" "),
            &parsed.body,
            &created,
            Some(now),
            priority_field,
            scheduled.as_deref(),
            None,
        ),
        CaptureKind::Transfer { .. } => {
            unreachable!("transfer capture is refused before item planning")
        }
        CaptureKind::TaskWithBlockId { block_id } => {
            format_task_line_with_status(
                fresh_base.unwrap_or(" "),
                &parsed.body,
                &created,
                Some(now),
                priority_field,
                scheduled.as_deref(),
                Some(block_id),
            )
        }
        CaptureKind::Bullet { block_id, .. } => {
            let mut line = format_bullet_line(
                &parsed.body,
                &created,
                priority_field,
                scheduled.as_deref(),
            );
            if let Some(block_id) = block_id {
                append_block_id(&mut line, block_id);
            }
            line
        }
        CaptureKind::SubBullet { .. } => format_sub_bullet_line(
            &parsed.body,
            priority_field,
            scheduled.as_deref(),
        ),
        CaptureKind::Pomodoro { block_id, .. } => format_pomodoro_task_line(
            &parsed.body,
            &created,
            Some(now),
            priority_field,
            scheduled.as_deref(),
            block_id,
        ),
        CaptureKind::PomodoroNote => {
            format_sub_bullet_line(&parsed.body, None, None)
        }
        CaptureKind::ProjectNote { .. } => {
            unreachable!(
                "project-note capture is planned by plan_project_note_item"
            )
        }
        CaptureKind::TaskToggle { .. } => {
            unreachable!("task toggle capture is rejected before this point")
        }
        CaptureKind::TaskTag { .. } => {
            unreachable!("task tag capture is planned before task creation")
        }
        CaptureKind::TaskSaseBlock { .. } => {
            unreachable!("sase block capture is planned before task creation")
        }
        CaptureKind::PomodoroAdjust { .. } => {
            unreachable!(
                "pomodoro adjustment capture is planned before this point"
            )
        }
        CaptureKind::PomodoroShift { .. } => {
            unreachable!("pomodoro shift capture is planned before this point")
        }
        CaptureKind::PomodoroSplit { .. } => {
            unreachable!("pomodoro split capture is planned before this point")
        }
        CaptureKind::PomodoroMerge { .. } => {
            unreachable!("pomodoro merge capture is planned before this point")
        }
        CaptureKind::PomodoroLink { .. } => {
            unreachable!("pomodoro link capture is planned before this point")
        }
        CaptureKind::PomodoroClose { .. } => {
            unreachable!("pomodoro close capture is planned before this point")
        }
        CaptureKind::PomodoroStart { .. } => {
            unreachable!("pomodoro start capture is planned before this point")
        }
        CaptureKind::PomodoroPast { .. } => {
            unreachable!("pomodoro past capture is refused before this point")
        }
        CaptureKind::TaskComplete { .. } => {
            unreachable!("task complete capture is planned before this point")
        }
        CaptureKind::Ref(_) => {
            unreachable!("reference capture is planned before this point")
        }
        CaptureKind::RecordNote { .. } => {
            unreachable!("record capture is planned by plan_record_note_item")
        }
        CaptureKind::RecordUpdate { .. } => {
            unreachable!("record update is planned by plan_record_note_item")
        }
        CaptureKind::NotePull { .. } => {
            unreachable!("note-pull capture is planned by plan_note_pull_item")
        }
        CaptureKind::NotebookNote { .. }
        | CaptureKind::NotebookSubNote { .. } => {
            unreachable!(
                "notebook capture is planned by plan_notebook_note_item"
            )
        }
        CaptureKind::NotebookCreate { .. } => {
            unreachable!(
                "notebook create is planned by plan_notebook_create_item"
            )
        }
    };
    let kind_label = capture_kind_label(&parsed.kind);
    let mut task_block_id = match &parsed.kind {
        CaptureKind::TaskWithBlockId { block_id } => Some(block_id.clone()),
        // A `:` task reports its id even when the guard creates it
        // unlinked (no Pomodoro write to read it back from).
        CaptureKind::Pomodoro { block_id, .. } => Some(block_id.clone()),
        _ => None,
    };
    let (relative_target, target) = match &parsed.kind {
        CaptureKind::PomodoroNote => {
            let day_file = pomodoro::day_file_for(&request.bob_dir);
            let relative_target = day_file
                .strip_prefix(&request.bob_dir)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| day_file.clone());
            (relative_target, day_file)
        }
        _ => {
            let relative_target = relative_target(parsed.route.as_deref());
            let target = request.bob_dir.join(&relative_target);
            (relative_target, target)
        }
    };
    // Stage an explicit `#type` marker on the new-task line before placement.
    // The marker is the authority: its field is written now, and the later
    // named-retype path must not overwrite it. Existing-target markers
    // were already refused in `item.rs`; only new tasks reach here.
    let mut marker_theme: Option<CaptureTaskThemeChange> = None;
    if let Some(marker) = parsed.type_marker.as_ref() {
        let is_new_task_kind = matches!(
            parsed.kind,
            CaptureKind::Task
                | CaptureKind::TaskWithBlockId { .. }
                | CaptureKind::Pomodoro { .. }
        );
        if is_new_task_kind && !parsed.body.trim().is_empty() {
            let applied = task_theme_context.apply_type_marker(
                planner,
                &target,
                &capture_line,
                marker,
                warnings,
            )?;
            capture_line = applied.task_line;
            marker_theme = Some(applied.summary);
        }
    }
    let has_sase_set = matches!(
        &parsed.sase_block,
        capture_language::SaseBlockIntent::Set(_)
    );
    let child_indent = (parsed.has_clip_site()
        || schedule_log_reason.is_some()
        || !parsed.sub_bullets.is_empty()
        || has_sase_set)
        .then(|| child_indent_unit(planner, &target))
        .transpose()?;
    let indent_unit = child_indent.as_deref().unwrap_or("\t").to_string();
    let is_multi_note = is_multi_note_capture(&parsed, request);
    stamp_child_site_sources(&mut parsed.sub_bullets);
    // Bodyless `%n %c` and section-list slots (`@notes#Ideas` / `- %c`)
    // file their clip lines directly with no wrapper, like notebook
    // bodyless clips and clipboard notes. The parent carries the only
    // site; a body-bearing note keeps today's indent.
    let is_bodyless_clip = parsed.body.trim().is_empty()
        && parsed.clip.is_some()
        && matches!(
            parsed.kind,
            CaptureKind::Bullet { .. } | CaptureKind::PomodoroNote
        );
    // A multi-note item resolves each drawer bullet against its existing
    // target inside `plan_multi_note_sub_bullet_item`; resolving them here
    // against an empty new-task drawer list would refuse `^prj` section
    // titles with the wrong scope's reason.
    let resolved_sub_bullets = if parsed.sub_bullets.is_empty() || is_multi_note
    {
        Vec::new()
    } else {
        resolve_new_task_drawer_bullets(
            &parsed.sub_bullets,
            &request.bob_dir,
            warnings,
        )?
    };
    // Clipboard notes render at the task's child level with no leading
    // indent unit (`- first line`), while a body-bearing note keeps
    // today's indent (`\t- first line`).
    let clip_indent: &str = if is_clip_note || is_bodyless_clip {
        ""
    } else {
        &indent_unit
    };
    // A multi-note item plans its sites itself, relative to each note
    // block it files, so the clipboard is planned once per item.
    let item_clip_sites = if is_multi_note {
        Vec::new()
    } else {
        effective_clip_sites(&parsed, request.forced_clip.as_ref())
    };
    let mut clip_sites = plan_clip_sites(
        &item_clip_sites,
        clip_indent,
        &indent_unit,
        "",
        clip_snapshot,
        clip_reservations,
        &request.bob_dir,
        now,
        request.no_clip,
        request.dry_run,
        warnings,
    )?;
    // The bodyless clipboard-notes form takes a dedicated output path below,
    // so stamp its parent rows on the clip site before deriving `clip_output`
    // and the returned ClipPlan. Other task-note captures stamp their
    // assembled block later, after authored and managed rows are ordered.
    if is_clip_note
        && let CaptureKind::SubBullet {
            target: sub_bullet_target,
            ..
        } = &parsed.kind
        && let Some(route) = parsed.route.as_deref()
    {
        let target = request.bob_dir.join(route_label(route));
        for site in &mut clip_sites {
            if site.site.owner != ClipSiteOwner::Parent {
                continue;
            }
            let rows = rows_with_role(
                &site.plan.output.lines,
                output::PreviewRowRole::Clip,
            );
            let rows = stamp_capture_note_block(
                planner,
                &target,
                sub_bullet_target,
                &rows,
                true,
                now,
                task_settings,
                record_context,
                warnings,
            )?;
            site.plan.output.lines =
                rows.into_iter().map(|row| row.text).collect();
        }
    }
    attach_clip_site_wires(
        &mut clip_sites,
        &parsed,
        clip_parent_line,
        clip_parent_start,
        clip_parent_end,
    );
    // Authored children with every line-owned site spliced after its
    // anchor's subtree (or in its slot). The parent site follows them all.
    let child_rows =
        assemble_child_rows(&resolved_sub_bullets, &clip_sites, |bullet| {
            authored_child_row(bullet, &indent_unit)
        })?;
    let parent_clip_rows = rows_with_role(
        parent_site_lines(&clip_sites),
        output::PreviewRowRole::Clip,
    );
    // The JSON `sub_bullets` keep reporting the authored rows only.
    let sub_bullet_lines: Vec<String> = child_rows
        .iter()
        .filter(|row| row.role != output::PreviewRowRole::Clip)
        .map(|row| row.text.clone())
        .collect();
    let (clip_output, clips) = clip_site_outputs(&clip_sites);
    let schedule_log = schedule_log_reason.and_then(|reason| {
        scheduled.as_deref().map(|scheduled| {
            capture_schedule_log::plan(
                child_indent.as_deref().unwrap_or("\t"),
                scheduled,
                reason,
                &task_log_stamp(now),
            )
        })
    });
    // Dependencies for a task this capture creates augment the block
    // before insertion: the managed child leads the authored children,
    // so duplicate bodies in one batch each land correctly.
    let new_task_dependencies = match &parsed.dependency_target {
        Some(target)
            if target.kind == ParsedDependencyTargetKind::NewTask
                && matches!(
                    parsed.kind,
                    CaptureKind::Task
                        | CaptureKind::TaskWithBlockId { .. }
                        | CaptureKind::Pomodoro { .. }
                ) =>
        {
            if parsed.dependencies.is_empty() {
                None
            } else {
                let status = match &parsed.kind {
                    CaptureKind::Pomodoro { .. } => '*',
                    _ => {
                        if let Some(base) = fresh_base {
                            scheduled
                                .as_deref()
                                .map(|_| '?')
                                .unwrap_or(base.chars().next().unwrap_or(' '))
                        } else {
                            scheduled.as_deref().map(|_| '?').unwrap_or(' ')
                        }
                    }
                };
                let (augmented, parts) = plan_new_task_dependencies(
                    dependency_ctx,
                    planner,
                    &request.bob_dir,
                    parsed.route.as_deref(),
                    target.block_id.as_deref(),
                    &capture_line,
                    status,
                    child_indent.as_deref(),
                    &parsed.dependencies,
                    warnings,
                )?;
                Some((augmented, parts))
            }
        }
        Some(target) if target.kind == ParsedDependencyTargetKind::NewTask => {
            return Err(CaptureError::io(
                "dependency invariant failed: new-task target on a non-task capture",
            ));
        }
        _ => None,
    };
    // Link guard for new tasks (§13.5, PDG4–PDG5): a task captured
    // into a blocked project lands `[?]` plus `#prj_is_blocked`, and
    // a `:` task that is Blocked after the gesture (own future
    // schedule, open `&` prerequisites, or project reasons) is
    // created unlinked with its seeds promoted.
    let mut new_task_dependencies = new_task_dependencies;
    let mut new_task_project_block: Option<ConsumePlan> = None;
    if matches!(
        parsed.kind,
        CaptureKind::Task
            | CaptureKind::TaskWithBlockId { .. }
            | CaptureKind::Pomodoro { .. }
    ) {
        // The `relative_target` binding below shadows the helper
        // of the same name; this inlines `relative_target(route)`.
        let dest_rel = parsed
            .route
            .as_deref()
            .map(|route| PathBuf::from(route_label(route)))
            .unwrap_or_else(|| PathBuf::from(INBOX_FILE));
        new_task_project_block = assess_destination_project(
            dependency_ctx,
            planner,
            &request.bob_dir,
            &dest_rel,
            today,
        )?;
        if new_task_project_block.is_some() {
            let status_types =
                note_tasks::read_settings(&request.bob_dir).status_types;
            let flip = |line: &str| {
                apply_new_task_project_block(line, &status_types)
                    .unwrap_or_else(|| line.to_string())
            };
            if let Some((augmented, _)) = &mut new_task_dependencies {
                augmented.task_line = flip(&augmented.task_line);
            }
            // Without `&` dependencies the plain capture line flips
            // below via `flipped_capture_line`.
        }
    }
    // Plain capture lines (no augmented dependency block) flip here;
    // augmented lines flipped above.
    let flipped_capture_line =
        match (&new_task_dependencies, &new_task_project_block) {
            (None, Some(_)) => {
                let status_types =
                    note_tasks::read_settings(&request.bob_dir).status_types;
                apply_new_task_project_block(&capture_line, &status_types)
                    .unwrap_or_else(|| capture_line.clone())
            }
            _ => capture_line.clone(),
        };
    let (mut block_first_line, block_child_rows) = match &new_task_dependencies
    {
        Some((augmented, _)) => {
            let mut children = vec![BlockRow::new(
                augmented.dep_child.clone(),
                output::PreviewRowRole::Managed,
            )];
            children.extend(child_rows.iter().cloned());
            (augmented.task_line.clone(), children)
        }
        None => (flipped_capture_line.clone(), child_rows.clone()),
    };
    // Bodyless clips file directly with no wrapper row. The empty parent
    // line never renders; child slots (none for the single-site bodyless
    // case) and the parent site's rows are the block.
    if is_bodyless_clip {
        block_first_line = String::new();
    }
    // PDG4/PDG5: a `:` task that is Blocked after the gesture is created
    // unlinked, and its seeds rise instead. A close links it as history
    // either way. Decided once here, so the birth stamp below and the
    // placement after it cannot disagree about whether this is a live pull.
    let mut blocked_reasons: Vec<BlockedReason> = Vec::new();
    if matches!(parsed.kind, CaptureKind::Pomodoro { .. }) {
        if let Some(date) = scheduled.as_deref()
            && date > date_string(today).as_str()
        {
            blocked_reasons.push(BlockedReason {
                kind: "local_schedule",
                label: format!("scheduled {date}"),
            });
        }
        if let Some((_, parts)) = new_task_dependencies.as_ref() {
            let open: Vec<String> = parts
                .summary
                .prerequisites
                .iter()
                .filter(|prereq| prereq.open)
                .map(|prereq| {
                    format!("[[{}#^{}]]", prereq.note, prereq.block_id)
                })
                .collect();
            if !open.is_empty() {
                blocked_reasons.push(BlockedReason {
                    kind: "local_dependency",
                    label: format!("waits on {}", open.join(", ")),
                });
            }
        }
        if let Some(project) = &new_task_project_block {
            blocked_reasons.extend(project.reasons.iter().cloned());
        }
    }
    let linked_at_birth = matches!(parsed.kind, CaptureKind::Pomodoro { .. })
        && blocked_reasons.is_empty()
        && !forward_blocked;
    // Fresh stamping is the final transformation of the newly created root
    // task line after its fields, identity, type/clock, dependencies,
    // merge-in, and derived status are settled.
    let fresh_stamp: Option<(String, String)> = if let Some(fresh) =
        parsed.fresh.as_ref()
    {
        if !matches!(
            parsed.kind,
            CaptureKind::Task
                | CaptureKind::TaskWithBlockId { .. }
                | CaptureKind::Pomodoro { .. }
        ) {
            None
        } else {
            let stamped = crate::native::freshness::placement::stamp_fresh(
                &block_first_line,
                today,
            );
            if let Some(refusal) = stamped.refused {
                return Err(CaptureError::usage(format!(
                    "`{}` cannot stamp this task fresh ({})",
                    fresh.token(),
                    refusal.as_str(),
                )));
            }
            block_first_line = stamped.line.clone();
            let lane = crate::native::freshness::fresh_policy::lane_for_ready(
                fresh.ready,
            );
            Some((
                crate::native::task_fields::format_calendar_date(today),
                lane.as_str().to_string(),
            ))
        }
    } else {
        if linked_at_birth {
            // Born into Today: the link itself confirms the task. The
            // dependency summary finds the task by this exact line.
            block_first_line = crate::native::freshness::confirm_today_link(
                &block_first_line,
                &self::relative_target(parsed.route.as_deref()),
                today,
            );
            if let Some((augmented, _)) = &mut new_task_dependencies {
                augmented.task_line.clone_from(&block_first_line);
            }
        }
        None
    };
    // Requirement canonicalization and `preview_rows` read these same rows.
    // Bodyless clips skip the empty parent row entirely.
    let mut capture_block_rows = if is_bodyless_clip {
        let mut rows = Vec::with_capacity(
            block_child_rows.len() + parent_clip_rows.len() + 1,
        );
        rows.extend(block_child_rows.iter().cloned());
        rows.extend(parent_clip_rows.iter().cloned());
        if let Some(schedule_log) = schedule_log.as_ref() {
            rows.extend(rows_with_role(
                &schedule_log.lines,
                output::PreviewRowRole::Log,
            ));
        }
        rows
    } else {
        assemble_capture_block(
            &block_first_line,
            &block_child_rows,
            &parent_clip_rows,
            schedule_log.as_ref().map(|log| log.lines.as_slice()),
        )
    };
    if let CaptureKind::SubBullet {
        target: sub_bullet_target,
        ..
    } = &parsed.kind
        && capture_language::req_bullets::ReqHost::from_kind(
            &parsed.kind,
            &parsed.body,
        ) != capture_language::req_bullets::ReqHost::SameLineReq
        && let Some(route) = parsed.route.as_deref()
    {
        let target_path =
            request.bob_dir.join(PathBuf::from(route_label(route)));
        capture_block_rows = stamp_capture_note_block(
            planner,
            &target_path,
            sub_bullet_target,
            &capture_block_rows,
            is_bodyless_clip,
            now,
            task_settings,
            record_context,
            warnings,
        )?;
    }
    if matches!(
        &parsed.kind,
        CaptureKind::Task
            | CaptureKind::TaskWithBlockId { .. }
            | CaptureKind::Pomodoro {
                start: None,
                close: None,
                ..
            }
    ) && let capture_language::SaseBlockIntent::Set(set) = &parsed.sase_block
    {
        if set.payload.trim().is_empty() && !set.machine.is_specified() {
            return Err(CaptureError::usage_code(
                capture_language::empty_sase_block_error(set.syntax),
                capture_language::INCOMPLETE_SASE_BLOCK_CODE,
            ));
        }
        let fence_lines = task_block_layout::render_sase_fence_lines(
            &indent_unit,
            set.machine.name(),
            &set.payload,
        );
        capture_block_rows.extend(rows_with_role(
            &fence_lines,
            output::PreviewRowRole::Authored,
        ));
    }
    let mut capture_block = block_text(&capture_block_rows);
    let capture_block_roles = capture_block_rows
        .iter()
        .map(|row| row.role)
        .collect::<Vec<_>>();
    let preview_block_before_canonicalization = capture_block.clone();
    let mut requirement_writes = Vec::new();
    if matches!(
        parsed.kind,
        CaptureKind::Task
            | CaptureKind::TaskWithBlockId { .. }
            | CaptureKind::Pomodoro { close: None, .. }
    ) && let Some(canonical) = task_block_layout::canonicalize_new_task_block(
        &capture_block,
        task_settings,
    ) {
        if let Some(requirements) = canonical.requirements.as_ref() {
            requirement_writes.push(RequirementWriteJson::from_canonical(
                requirements,
                request.dry_run,
            ));
        }
        capture_block = canonical.updated;
    }
    let mut preview_rows = if matches!(
        &parsed.kind,
        CaptureKind::Task
            | CaptureKind::TaskWithBlockId { .. }
            | CaptureKind::Bullet { .. }
            | CaptureKind::PomodoroNote
            | CaptureKind::Pomodoro { close: None, .. }
    ) {
        preview_rows_after_reorder(
            &preview_block_before_canonicalization,
            &capture_block,
            &capture_block_roles,
        )
    } else {
        Vec::new()
    };
    if is_clip_note {
        // An unread clip has nothing to stage (a dry run with `--no-clip`):
        // validate the parent and drawer read-only below and return before
        // any write. A saved clip was read, so it files as usual.
        if clip_sites.iter().any(|site| {
            site.plan.output.status == capture_clip::ClipStatus::NotRead
        }) {
            let CaptureKind::SubBullet {
                target: clip_target,
                section: clip_section,
            } = parsed.kind.clone()
            else {
                return Err(CaptureError::io(
                    "clipboard-notes invariant failed: not a sub-bullet",
                ));
            };
            let route = parsed.route.clone().ok_or_else(|| {
                CaptureError::io(
                    "sub-bullet capture invariant failed: route is missing",
                )
            })?;
            let relative = PathBuf::from(route_label(&route));
            let absolute = request.bob_dir.join(&relative);
            let contents = planner.read_existing(&absolute)?;
            let settings = note_tasks::read_settings(&request.bob_dir);
            let scan = note_tasks::scan(&contents, &settings);
            let parent_block_id = match &clip_target {
                SubBulletTarget::BlockId(block_id) => block_id.clone(),
                _ => {
                    return Err(CaptureError::io(
                        "clipboard-notes invariant failed: not a block ID target",
                    ));
                }
            };
            let parent = match scan.by_block_id(&parent_block_id) {
                BlockIdLookup::Found(task) => task,
                BlockIdLookup::NotATask {
                    line_index,
                    excerpt,
                } => {
                    return Err(CaptureError::io(format!(
                    "^{parent_block_id} in {route}.md is not a task (line {}: {excerpt})",
                    line_index + 1
                )));
                }
                BlockIdLookup::Duplicate(count) => {
                    return Err(CaptureError::io(format!(
                    "block ID ^{parent_block_id} appears {count} times in {route}.md; make it unique before capturing"
                )));
                }
                BlockIdLookup::Missing => {
                    let choices = format!(
                        "run 'bob capture-tasks -r {route}' to list task block IDs"
                    );
                    let message = match scan.suggest_block_id(&parent_block_id) {
                    Some(suggestion) => format!(
                        "no task with block ID ^{parent_block_id} in {route}.md; did you mean ^{suggestion}? ({choices})"
                    ),
                    None => format!(
                        "no task with block ID ^{parent_block_id} in {route}.md ({choices})"
                    ),
                };
                    return Err(CaptureError::io(message));
                }
            };
            let parent_line = parent.line_index + 1;
            let parent_text = parent.description.clone();
            let parent_status_symbol = parent.status_symbol;
            let parent_status_name = parent.status_name.clone();
            let parent_block = parent.block_id.clone();
            let parent_index = parent.line_index;
            let (drawer_json, placement) = if let Some(selector) =
                clip_section.as_ref()
            {
                if capture_drawers::is_prj_parent(&contents, parent) {
                    let catalog =
                        capture_drawers::load_drawer_catalog(&request.bob_dir)
                            .unwrap_or_default();
                    let drawers =
                        capture_drawers::project_h2_drawers(&contents);
                    let resolved = capture_drawers::resolve_h2_for_write(
                        &drawers,
                        &selector.text,
                        selector.exact,
                        &catalog,
                        &route,
                        parent.block_id.as_deref(),
                    )
                    .map_err(|error| {
                        CaptureError::usage_code(
                            error.message.clone(),
                            error.code,
                        )
                    })?;
                    if let Some(message) = resolved.warning.clone() {
                        warnings.push(CaptureWarning::Structured(
                            StructuredCaptureWarning {
                                code: "drawer_near_catalog",
                                label: None,
                                count: None,
                                message,
                            },
                        ));
                    }
                    let created = resolved.created;
                    let (drawer, placement) = match resolved.outcome {
                        capture_drawers::DrawerResolveOutcome::Existing {
                            drawer,
                        } => {
                            let (offset, _) =
                                capture_drawers::h2_insert_position(
                                    &contents, &drawer,
                                );
                            let placement = if offset >= contents.len() {
                                Placement::Appended
                            } else {
                                Placement::Inserted
                            };
                            (
                                DrawerJson {
                                    title: drawer.title.clone(),
                                    key: drawer.key.clone(),
                                    marker: drawer.marker,
                                    created,
                                },
                                placement,
                            )
                        }
                        capture_drawers::DrawerResolveOutcome::Create {
                            title,
                            key,
                            marker,
                            ..
                        } => (
                            DrawerJson {
                                title: title.clone(),
                                key,
                                marker,
                                created,
                            },
                            Placement::Appended,
                        ),
                    };
                    (Some(drawer), placement)
                } else {
                    let catalog =
                        capture_drawers::load_drawer_catalog(&request.bob_dir)
                            .unwrap_or_default();
                    let drawers = capture_drawers::drawers(&contents, parent);
                    let resolved = capture_drawers::resolve_drawer_for_write(
                        &drawers,
                        &selector.text,
                        selector.exact,
                        &catalog,
                        &route,
                        parent.block_id.as_deref(),
                        capture_drawers::DrawerScope::Task,
                    )
                    .map_err(|error| {
                        CaptureError::usage_code(
                            error.message.clone(),
                            error.code,
                        )
                    })?;
                    if let Some(message) = resolved.warning.clone() {
                        warnings.push(CaptureWarning::Structured(
                            StructuredCaptureWarning {
                                code: "drawer_near_catalog",
                                label: None,
                                count: None,
                                message,
                            },
                        ));
                    }
                    let created = resolved.created;
                    let drawer = match resolved.outcome {
                        capture_drawers::DrawerResolveOutcome::Existing {
                            drawer,
                        } => {
                            let insertion = capture_drawers::drawer_insertion(
                                &contents, &drawer,
                            );
                            let placement =
                                if insertion.offset >= contents.len() {
                                    Placement::Appended
                                } else {
                                    Placement::Inserted
                                };
                            (
                                DrawerJson {
                                    title: drawer.title.clone(),
                                    key: drawer.key.clone(),
                                    marker: drawer.marker,
                                    created,
                                },
                                placement,
                            )
                        }
                        capture_drawers::DrawerResolveOutcome::Create {
                            title,
                            key,
                            marker,
                            ..
                        } => {
                            // A new drawer header uses its drawer slot;
                            // `NOTES` goes first among drawers, while other
                            // drawers stay before the trailing logs.
                            let anchor =
                                task_block_layout::drawer_header_offset(
                                    &contents,
                                    parent,
                                    key == task_block_layout::NOTES_KEY,
                                );
                            let placement = if anchor >= contents.len() {
                                Placement::Appended
                            } else {
                                Placement::Inserted
                            };
                            (
                                DrawerJson {
                                    title: title.clone(),
                                    key,
                                    marker,
                                    created,
                                },
                                placement,
                            )
                        }
                    };
                    (Some(drawer.0), drawer.1)
                }
            } else {
                // Report where the note lands without staging it: the
                // block-layout module owns the authored slot or `NOTES`
                // home for a requirement owner.
                let (drawer, offset) = match task_block_layout::note_home(
                    &contents, parent, &settings,
                ) {
                    task_block_layout::NoteHome::Loose(slot) => {
                        (None, slot.offset)
                    }
                    task_block_layout::NoteHome::Notes(drawer) => {
                        let offset = if capture_drawers::is_prj_parent(
                            &contents, parent,
                        ) {
                            capture_drawers::h2_insert_position(
                                &contents, &drawer,
                            )
                            .0
                        } else {
                            capture_drawers::drawer_insertion(
                                &contents, &drawer,
                            )
                            .offset
                        };
                        (
                            Some(DrawerJson {
                                title: drawer.title,
                                key: drawer.key,
                                marker: drawer.marker,
                                created: false,
                            }),
                            offset,
                        )
                    }
                    task_block_layout::NoteHome::NewNotes => {
                        let title = task_block_layout::notes_create_title(
                            &contents, parent,
                        );
                        let prj =
                            capture_drawers::is_prj_parent(&contents, parent);
                        let offset = if prj {
                            contents.len()
                        } else {
                            task_block_layout::drawer_header_offset(
                                &contents, parent, true,
                            )
                        };
                        // New `NOTES` headers are task drawers; a `^prj`
                        // parent owns a `## Notes` section instead.
                        let marker = if prj {
                            capture_drawers::DrawerMarker::Section
                        } else {
                            capture_drawers::DrawerMarker::Bold
                        };
                        (
                            Some(DrawerJson {
                                title: title.to_string(),
                                key: task_block_layout::NOTES_KEY.to_string(),
                                marker,
                                created: true,
                            }),
                            offset,
                        )
                    }
                };
                let placement = if offset >= contents.len() {
                    Placement::Appended
                } else {
                    Placement::Inserted
                };
                (drawer, placement)
            };
            let kind_label = capture_kind_label(&parsed.kind);
            let created = date_string(today);
            let route_label_str =
                parsed.route.as_deref().map(route_label).unwrap_or_default();
            let relative_str = relative.to_string_lossy().into_owned();
            let route_str = parsed.route.clone().unwrap_or_default();
            let details = SubBulletCaptureDetails {
                block_id: parent_block.clone(),
                parent_line,
                parent_text: parent_text.clone(),
                drawer: drawer_json.clone(),
                parent_status_symbol,
                parent_status_name: parent_status_name.clone(),
            };
            let task_ref = TaskBlockRef {
                target: absolute.clone(),
                relative_target: relative_str.clone(),
                route: route_str.clone(),
                line: parent_index,
                block_id: parent_block.clone(),
                role: TaskBlockRole::SubBullet,
            };
            return Ok(PlannedCaptureItem {
                result: CaptureItemResult {
                    existing_sase_block: None,
                    task_edit: None,
                    machine: None,
                    inferred_route: None,
                    snooze: None,
                    note_pull: None,
                    record_note: None,
                    notebook: None,
                    requirements: Vec::new(),
                    ok: true,
                    dry_run: request.dry_run,
                    routed: parsed.route.is_some(),
                    route_label: route_label_str,
                    route: parsed.route.clone(),
                    relative_target: relative_str,
                    target: absolute.display().to_string(),
                    text: String::new(),
                    task_line: String::new(),
                    task_theme: None,
                    type_relocation: None,
                    kind: kind_label,
                    fanout: None,
                    created,
                    scheduled: None,
                    priority: None,
                    priority_label: None,
                    fresh: None,
                    fresh_lane: None,
                    placement,
                    sub_bullets: Vec::new(),
                    notes: Vec::new(),
                    drawers: Vec::new(),
                    clip: clip_output,
                    clips,
                    schedule_log: None,
                    block_id: parent_block.clone(),
                    day_file: None,
                    block_link: None,
                    pomodoro_link_placement: None,
                    parent_line: Some(details.parent_line),
                    parent_text: Some(details.parent_text.clone()),
                    drawer: details.drawer.clone(),
                    task_line_todos: Default::default(),
                    marks: Vec::new(),
                    preview_rows: Vec::new(),
                    parent_status_symbol: Some(details.parent_status_symbol),
                    parent_status_name: Some(
                        details.parent_status_name.clone(),
                    ),
                    toggle_direction: None,
                    previous_task_line: None,
                    status_symbol: None,
                    status_name: None,
                    previous_status_symbol: None,
                    previous_status_name: None,
                    pomodoro_name: None,
                    creates_pomodoro: None,
                    pomodoro_already_linked: None,
                    removed_pomodoro_links: None,
                    removed_scheduled: None,
                    pomodoro_selector_unused: None,
                    toggle_behavior: None,
                    status_changed: None,
                    pomodoro_link_action: None,
                    pomodoro_link_source: None,
                    pomodoro_link_destination: None,
                    project_note: None,
                    pomodoro_start: None,
                    pomodoro_adjust: None,
                    pomodoro_shift: None,
                    pomodoro_split: None,
                    pomodoro_merge: None,
                    pomodoro_close: None,
                    pomodoro_past: None,
                    pomodoro_reset: None,
                    dependency_update: None,
                    consumed_links: Vec::new(),
                    task_complete: None,
                    took: None,
                    past_record: None,
                    toggle_task_description: None,
                    r#ref: None,
                    gmail: Vec::new(),
                    link_guard: None,
                    dropped_dependencies: Vec::new(),
                    blocks_line_updates: Vec::new(),
                    minted_dependent_block_id: None,
                    dependency_updates: Vec::new(),
                    minted_blocker_block_id: None,
                    relation_updates: Vec::new(),
                    relation_cancels: Vec::new(),
                    relation_completes: Vec::new(),
                    relation_merge_output: Default::default(),
                    transfer_move_output: Default::default(),
                    linked_from_line_updates: Vec::new(),
                    minted_relation_block_ids: Vec::new(),
                    mirror_skipped: Vec::new(),
                    list: None,
                    relation_label_hides: Vec::new(),
                    relation_successors: Vec::new(),
                    relation_held: Vec::new(),
                    relation_check: None,
                    relation_groups: Vec::new(),
                },
                clip_plans: into_clip_plans(clip_sites),
                pomodoro_refs: Vec::new(),
                task_block_refs: vec![task_ref],
                project_move_landings: Vec::new(),
                req_owners: Vec::new(),
                req_closing: None,
            });
        }
        // Clipboard notes are direct children with no wrapper bullet: the
        // clip lines already carry no leading indent unit, and the existing
        // sub-bullet writer prefixes the task's child indentation.
        block_first_line = String::new();
        capture_block = parent_site_lines(&clip_sites).join("\n");
    }
    // Set when a `:` task is created unlinked below (PDG4/PDG5).
    let mut new_task_link_guard: Option<LinkGuardJson> = None;
    // A separate `#type` on a body-bearing `@route+id` / `--task-ref` child
    // retypes the target in the same transaction. Stage the `[type::]` edit
    // before the child write; a later failure leaves the vault
    // byte-identical because the batch never commits. Only marker-only
    // `@route+id #type` (Ensure Next) keeps its lane behavior elsewhere.
    // An ID-less `--task-ref` selection retypes by line index without minting
    // an ID, link, or lane change; its child resolves via a recomputed ref.
    let mut sub_bullet_retype: Option<(
        String,
        ExistingTypeMarkerApplication,
        Option<String>,
        SubBulletTarget,
    )> = None;
    if let (
        Some(marker),
        CaptureKind::SubBullet {
            target: sub_bullet_target,
            ..
        },
    ) = (parsed.type_marker.clone(), &parsed.kind)
    {
        let route = parsed.route.as_deref().ok_or_else(|| {
            CaptureError::io(
                "sub-bullet capture invariant failed: route is missing",
            )
        })?;
        let target_path =
            request.bob_dir.join(PathBuf::from(route_label(route)));
        match sub_bullet_target {
            SubBulletTarget::BlockId(block_id) => {
                let block_id_owned = block_id.clone();
                let original = read_staged_task_line(
                    planner,
                    &request.bob_dir,
                    &target_path,
                    route,
                    &block_id_owned,
                )?;
                let applied = task_theme_context
                    .apply_type_marker_to_existing(
                        planner,
                        &target_path,
                        route,
                        &block_id_owned,
                        &marker,
                        warnings,
                    )?;
                let effective =
                    SubBulletTarget::BlockId(block_id_owned.clone());
                sub_bullet_retype =
                    Some((original, applied, Some(block_id_owned), effective));
            }
            SubBulletTarget::Ref { line, digest } => {
                let contents = planner.read_existing(&target_path)?;
                let settings = note_tasks::read_settings(&request.bob_dir);
                let scan = note_tasks::scan(&contents, &settings);
                let (line_index, block_id_opt) = match scan
                    .by_ref(*line, digest)
                {
                    RefLookup::Found(task) => {
                        (task.line_index, task.block_id.clone())
                    }
                    RefLookup::Stale => {
                        return Err(CaptureError::io(format!(
                            "the selected task is no longer in {route}.md; rerun the task picker"
                        )));
                    }
                    RefLookup::Ambiguous => {
                        return Err(CaptureError::io(format!(
                            "the selected task matches more than one line in {route}.md; rerun the task picker"
                        )));
                    }
                };
                if let Some(block_id_owned) = block_id_opt {
                    let original = read_staged_task_line(
                        planner,
                        &request.bob_dir,
                        &target_path,
                        route,
                        &block_id_owned,
                    )?;
                    let applied = task_theme_context
                        .apply_type_marker_to_existing(
                            planner,
                            &target_path,
                            route,
                            &block_id_owned,
                            &marker,
                            warnings,
                        )?;
                    let effective =
                        SubBulletTarget::BlockId(block_id_owned.clone());
                    sub_bullet_retype = Some((
                        original,
                        applied,
                        Some(block_id_owned),
                        effective,
                    ));
                } else {
                    let original =
                        line_text_at(&contents, line_index)?.to_string();
                    let applied = task_theme_context
                        .apply_type_marker_to_existing_line(
                            planner,
                            &target_path,
                            route,
                            line_index,
                            &marker,
                            warnings,
                        )?;
                    let updated = planner.read_existing(&target_path)?;
                    let edited_line =
                        line_text_at(&updated, line_index)?.to_string();
                    let new_digest = note_tasks::line_digest(&edited_line);
                    let effective = SubBulletTarget::Ref {
                        line: line_index + 1,
                        digest: new_digest,
                    };
                    sub_bullet_retype =
                        Some((original, applied, None, effective));
                }
            }
        }
    }
    if is_multi_note_capture(&parsed, request) {
        return plan_multi_note_sub_bullet_item(
            request,
            parsed,
            parsed_item.index,
            now,
            today,
            planner,
            task_settings,
            warnings,
            record_context,
            dependency_ctx,
            task_theme_context,
            sub_bullet_retype,
            MultiNoteClip {
                snapshot: clip_snapshot,
                reservations: clip_reservations,
                parent_line: clip_parent_line,
                parent_start: clip_parent_start,
                parent_end: clip_parent_end,
            },
            preview_marks,
        );
    }
    let mut created_section: Option<String> = None;
    let mut note_plan = match &parsed.kind {
        CaptureKind::SubBullet {
            target: sub_bullet_target,
            section,
        } => {
            let route = parsed.route.as_deref().ok_or_else(|| {
                CaptureError::io(
                    "sub-bullet capture invariant failed: route is missing",
                )
            })?;
            // After a retype the parent line digest changed, so the child
            // resolves via the validated post-edit selection: stable block ID
            // when one exists, otherwise the recomputed ref for an ID-less
            // parent. Never retry against the old digest.
            let effective_target = if let Some((_, _, _, effective)) =
                sub_bullet_retype.as_ref()
            {
                effective
            } else {
                sub_bullet_target
            };
            if capture_language::req_bullets::ReqHost::from_kind(
                &parsed.kind,
                &parsed.body,
            ) == capture_language::req_bullets::ReqHost::SameLineReq
            {
                if parsed.scheduled_offset.is_some()
                    || parsed.priority_level.is_some()
                {
                    return Err(CaptureError::usage(
                        "A task requirement cannot carry a schedule or priority marker",
                    ));
                }
                let indent = child_indent
                    .as_deref()
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        child_indent_unit(planner, &target)
                            .unwrap_or_else(|_| "\t".to_string())
                    });
                let rendered = render_same_line_req_block(
                    &parsed.body,
                    &parsed.sub_bullets,
                    &clip_sites,
                    &indent,
                )?;
                let mut blocks = [rendered.clone()];
                let (plan, report) = plan_insert_reqs_capture(
                    planner,
                    &request.bob_dir,
                    &target,
                    route,
                    effective_target,
                    section.as_ref(),
                    &mut blocks,
                    now,
                    request.dry_run,
                )?;
                // `task_line` reads the gated head, so the preview shows
                // the `created_at` the commit writes.
                if blocks[0] != rendered
                    && let Some(head) = blocks[0].split('\n').next()
                {
                    block_first_line = head.to_string();
                }
                requirement_writes.push(report);
                plan
            } else {
                plan_sub_bullet_capture(
                    planner,
                    &request.bob_dir,
                    &target,
                    task_settings,
                    route,
                    effective_target,
                    section.as_ref(),
                    &capture_block,
                    warnings,
                )?
            }
        }
        CaptureKind::Pomodoro {
            block_id,
            pomodoro_name,
            pomodoro_name_is_literal,
            start,
            close,
        } => {
            let route = parsed.route.as_deref().ok_or_else(|| {
                CaptureError::io(
                    "Pomodoro capture invariant failed: route is missing",
                )
            })?;
            if let Some(close_spec) = close.clone() {
                if !parsed.blocked_tasks.is_empty() {
                    return Err(CaptureError::usage(
                        capture_language::close_blocked_task_error(
                            &close_star_marker(&parsed),
                        ),
                    ));
                }
                // The augmented block already carries the managed child;
                // the close path only needs the summary parts.
                let close_dependencies =
                    new_task_dependencies.as_ref().map(|(augmented, parts)| {
                        (augmented.task_line.clone(), parts.clone())
                    });
                return plan_pomodoro_close_task_item(
                    request,
                    parsed.clone(),
                    now,
                    today,
                    planner,
                    warnings,
                    route,
                    block_id,
                    &close_spec,
                    &capture_block,
                    close_dependencies,
                    dependency_ctx,
                    task_theme_context,
                    preview_marks,
                );
            }
            // PDG4/PDG5: a Blocked `:` task stays unlinked. The close arm
            // above is exempt: links under the Pomodoro the same gesture
            // closes are history.
            if blocked_reasons.is_empty() && !defer_pomodoro_link {
                plan_capture_with_pomodoro_link(
                    planner,
                    &request.bob_dir,
                    &target,
                    route,
                    block_id,
                    pomodoro_name.as_deref(),
                    *pomodoro_name_is_literal,
                    start.as_ref(),
                    &capture_block,
                    now,
                    task_theme_context,
                    warnings,
                )?
            } else {
                // Forward-blocked `:id` items skip the Task Link in
                // Pass 1. Empty `blocked_reasons` here means every
                // blocking edge is still in Pass 2; settlement fills
                // `link_guard` after those writes. Keep any Pass 1
                // reasons (schedule, backward deps, project) so a
                // later empty Depends-On scan cannot drop them.
                if !blocked_reasons.is_empty() {
                    let mut promoted = Vec::new();
                    if let Some(project) = new_task_project_block {
                        // `&` seeds already rose inside
                        // `plan_new_task_dependencies`; only the project's
                        // seeds still need promotion.
                        promoted = promote_consume_plan(
                            dependency_ctx,
                            planner,
                            &request.bob_dir,
                            project,
                            &format!("new task ^{block_id}"),
                        )?;
                    }
                    new_task_link_guard = Some(LinkGuardJson::not_linked(
                        &blocked_reasons,
                        promoted,
                        None,
                    ));
                }
                plan_capture_to_target(
                    planner,
                    &request.bob_dir,
                    &target,
                    &capture_block,
                    &parsed.kind,
                )?
                .plan
            }
        }
        CaptureKind::PomodoroNote => {
            plan_pomodoro_note_capture(planner, &target, &capture_block)?
        }
        CaptureKind::ProjectNote { .. } => {
            return Err(CaptureError::io(
                "project-note capture invariant failed: wrong write planner",
            ));
        }
        _ => {
            let write = plan_capture_to_target(
                planner,
                &request.bob_dir,
                &target,
                &capture_block,
                &parsed.kind,
            )?;
            // A block ID finds the task again. Without one, only its line
            // does, and only a task with a TODO or an agent is looked up.
            if let Some(line) = write.task_line
                && task_block_id.is_none()
                && (mentions_todo(&capture_block)
                    || mentions_agent(&capture_block))
            {
                planner.follow_task(earlier_items.len(), &target, line);
            }
            created_section = write.created_section;
            write.plan
        }
    };
    if let Some(title) = created_section {
        preview_rows
            .splice(0..0, output::PreviewRowJson::section_heading(&title));
    }
    if let (
        Some(marker),
        CaptureKind::Pomodoro {
            pomodoro_name: Some(_),
            ..
        },
        Some(pomodoro),
    ) = (
        parsed.type_marker.as_ref(),
        &parsed.kind,
        note_plan.pomodoro.as_ref(),
    ) {
        task_theme_context.validate_type_marker_agreement(
            &marker.name,
            marker.literal,
            pomodoro.details.pomodoro_name.as_deref(),
        )?;
    }
    // A SubBullet retype moves a live Task Link with the existing D8
    // relocation when the parent carries a block ID. An ID-less parent has
    // no live block-ID link to relocate. No Ensure Next, no new Task Link,
    // and no lane change either way.
    let mut sub_bullet_type_relocation: Option<TypeRelocationJson> = None;
    let mut sub_bullet_task_theme: Option<CaptureTaskThemeChange> = None;
    let mut sub_bullet_previous: Option<String> = None;
    if let Some((original, applied, block_id_opt, _)) = sub_bullet_retype {
        sub_bullet_task_theme = Some(applied.summary.clone());
        sub_bullet_previous = Some(original);
        if let Some(block_id_owned) = block_id_opt
            && let Some(relocation) = task_theme_context.relocate_for_retype(
                planner,
                &applied.task_path,
                &block_id_owned,
                &applied.type_key,
                &applied.type_name,
                now,
                &mut note_plan.pomodoro_refs,
                warnings,
            )?
        {
            sub_bullet_type_relocation = Some(relocation.json);
        }
    }
    let mut pomodoro_refs = std::mem::take(&mut note_plan.pomodoro_refs);
    // Dependency effects report through `task_blocks` with the new
    // `dependency` / `dependency_target` roles, and through the
    // `dependency_update` / `dependency_updates[]` preview. BLOCKS-mirror
    // rows ride additively as `blocks_line_updates` plus the singular
    // `minted_dependent_block_id` (§14.11). `*` mints report separately
    // as `minted_blocker_block_id`.
    let mut dependency_summaries: Vec<DependencyUpdateJson> = Vec::new();
    let mut blocks_line_updates: Vec<BlocksLineUpdateJson> = Vec::new();
    let mut absorbed_plain_links: Vec<AbsorbedPlainLinkJson> = Vec::new();
    let mut dependency_linked_from_updates: Vec<BlocksLineUpdateJson> =
        Vec::new();
    let mut minted_dependent_block_id: Option<MintedDependentBlockIdJson> =
        None;
    let mut dependency_block_refs: Vec<TaskBlockRef> = Vec::new();
    match &parsed.dependency_target {
        Some(target) if target.kind == ParsedDependencyTargetKind::NewTask => {
            if let Some((augmented, parts)) = &new_task_dependencies {
                if let Some(tracked) = locate_new_task_ref(
                    planner,
                    &request.bob_dir,
                    parts,
                    &augmented.task_line,
                ) {
                    if let Some(minted) = parts.blocks.minted.clone() {
                        minted_dependent_block_id =
                            Some(MintedDependentBlockIdJson {
                                line: tracked.line + 1,
                                ..minted
                            });
                    }
                    dependency_block_refs.push(tracked);
                } else if let Some(minted) = parts.blocks.minted.clone() {
                    minted_dependent_block_id = Some(minted);
                }
                dependency_block_refs.extend(parts.target_refs.clone());
                pomodoro_refs.extend(parts.pomodoro_refs.iter().copied());
                dependency_summaries.push(parts.summary.clone());
                blocks_line_updates = parts.blocks.updates.clone();
            }
        }
        Some(target)
            if target.kind == ParsedDependencyTargetKind::ExistingTask
                && matches!(parsed.kind, CaptureKind::SubBullet { .. }) =>
        {
            let (route, block_id) = match target {
                ParsedDependencyTarget {
                    route: Some(route),
                    block_id: Some(block_id),
                    ..
                } => (route.clone(), block_id.clone()),
                _ => {
                    return Err(CaptureError::io(
                        "dependency invariant failed: existing-task target without route and block ID",
                    ));
                }
            };
            // Prose captures normally first; the modifiers belong to the
            // explicit parent task, outside any child section. `&` first,
            // then `*` with no Next cap.
            if !parsed.dependencies.is_empty() {
                let update = plan_existing_task_dependencies(
                    dependency_ctx,
                    planner,
                    &request.bob_dir,
                    now,
                    &DependentRef::from_route(&route, &block_id),
                    &parsed.dependencies,
                    warnings,
                    ExistingDependencyOptions::ampersand(),
                )?;
                absorb_dependency_write(
                    update,
                    &mut dependency_summaries,
                    &mut dependency_block_refs,
                    &mut pomodoro_refs,
                    &mut blocks_line_updates,
                    &mut absorbed_plain_links,
                    &mut dependency_linked_from_updates,
                );
            }
        }
        _ => {}
    }
    if !parsed.blocked_tasks.is_empty() {
        let owner = star_owner_ref(
            &parsed,
            &relative_target,
            task_block_id.as_deref(),
            minted_dependent_block_id.as_ref(),
            minted_blocker_block_id.as_ref(),
        )?;
        let options = match &parsed.dependency_target {
            Some(target)
                if target.kind == ParsedDependencyTargetKind::ExistingTask =>
            {
                ExistingDependencyOptions::star_existing_owner()
            }
            _ => ExistingDependencyOptions::star_new_blocker(),
        };
        let writes = plan_blocked_task_writes(
            dependency_ctx,
            planner,
            &request.bob_dir,
            now,
            &owner,
            &parsed.blocked_tasks,
            warnings,
            options,
        )?;
        for write in writes {
            absorb_dependency_write(
                write,
                &mut dependency_summaries,
                &mut dependency_block_refs,
                &mut pomodoro_refs,
                &mut blocks_line_updates,
                &mut absorbed_plain_links,
                &mut dependency_linked_from_updates,
            );
        }
        let relocated = locate_task_by_block_id(
            dependency_ctx,
            planner,
            &request.bob_dir,
            &owner.relative,
            &owner.block_id,
        )?;
        if let Some(minted) = minted_blocker_block_id.as_mut() {
            minted.line = relocated.line + 1;
        }
        if matches!(
            parsed.kind,
            CaptureKind::Task
                | CaptureKind::TaskWithBlockId { .. }
                | CaptureKind::Pomodoro { .. }
        ) {
            let contents = current_note_text(planner, &relocated.target)?;
            if let Some(line) = contents.lines().nth(relocated.line) {
                block_first_line = line.to_string();
            }
            if task_block_id.is_none() {
                task_block_id = relocated.block_id.clone();
            }
        }
    }
    let mut relation_updates: Vec<RelationUpdateJson> = Vec::new();
    let mut relation_cancels: Vec<RelationCancelJson> = Vec::new();
    let mut relation_completes: Vec<RelationCompleteJson> = Vec::new();
    let mut relation_merge_output = RelationMergeOutput::default();
    let mut close_day_file: Option<String> = None;
    let mut close_task_block_refs: Vec<TaskBlockRef> = Vec::new();
    let mut close_req_owners: Vec<
        crate::native::task_complete::req_close::ReqCloseOwner,
    > = Vec::new();
    let mut linked_from_line_updates = dependency_linked_from_updates;
    let mut mirror_skipped: Vec<MirrorSkippedJson> = Vec::new();
    if !parsed.relations.is_empty() {
        let owner = locate_relation_owner(
            dependency_ctx,
            planner,
            &request.bob_dir,
            &parsed,
            &relative_target,
            task_block_id.as_deref(),
            minted_dependent_block_id.as_ref(),
            minted_blocker_block_id.as_ref(),
            &block_first_line,
        )?;
        let owner_kind = match &parsed.dependency_target {
            Some(target)
                if target.kind == ParsedDependencyTargetKind::ExistingTask =>
            {
                RelationOwnerKind::Existing
            }
            _ => RelationOwnerKind::New,
        };
        if is_new_task_capture
            && owner_kind == RelationOwnerKind::New
            && let Some(block_id) = owner.block_id.as_deref()
        {
            planner.record_created_task(
                &request.bob_dir.join(&owner.relative),
                block_id,
            );
        }
        let staged = plan_item_relations(
            dependency_ctx,
            planner,
            request,
            (&parsed).into(),
            &owner,
            owner_kind,
            now,
            warnings,
            preview_marks,
        )?;
        let reports = staged.writes;
        let close = staged.close;
        relation_updates = reports.updates;
        linked_from_line_updates.extend(reports.linked_from);
        minted_relation_block_ids.extend(reports.minted);
        mirror_skipped = reports.skipped;
        dependency_block_refs.extend(reports.source_refs);
        relation_cancels = close.cancels;
        relation_completes = close.completes;
        relation_merge_output = RelationMergeOutput {
            merges: close.merges,
            offer_rows: close.merge_offer_rows,
            merge_line_origins: close.merge_line_origins,
            ..Default::default()
        };
        pomodoro_refs.extend(close.pomodoro_refs);
        close_task_block_refs = close.task_block_refs;
        close_req_owners = close.req_owners;
        close_day_file = close.day_file;
        if let Some(block_id) = reports.owner_block_id.as_deref() {
            let relocated = locate_task_by_block_id(
                dependency_ctx,
                planner,
                &request.bob_dir,
                &owner.relative,
                block_id,
            )?;
            for minted in &mut minted_relation_block_ids {
                if minted.block_id == block_id {
                    minted.line = relocated.line + 1;
                    minted.path = relocated.relative_target.clone();
                }
            }
            if matches!(
                parsed.kind,
                CaptureKind::Task
                    | CaptureKind::TaskWithBlockId { .. }
                    | CaptureKind::Pomodoro { .. }
            ) {
                let contents = current_note_text(planner, &relocated.target)?;
                if let Some(line) = contents.lines().nth(relocated.line) {
                    block_first_line = line.to_string();
                }
                if task_block_id.is_none() {
                    task_block_id = relocated.block_id.clone();
                }
            }
        }
    }
    // Sub-bullet `under` uses the parent's final status, including `&`
    // writes that never enter the `*` block above.
    if let Some(details) = note_plan.sub_bullet.as_mut()
        && !dependency_summaries.is_empty()
        && let Some(target) = parsed.dependency_target.as_ref()
        && target.kind == ParsedDependencyTargetKind::ExistingTask
        && let (Some(route), Some(block_id)) =
            (target.route.as_deref(), target.block_id.as_deref())
    {
        let owner = DependentRef::from_route(route, block_id);
        let relocated = locate_task_by_block_id(
            dependency_ctx,
            planner,
            &request.bob_dir,
            &owner.relative,
            &owner.block_id,
        )?;
        let contents = current_note_text(planner, &relocated.target)?;
        let scan = note_tasks::scan(&contents, dependency_ctx.settings());
        if let Ok(task) = lookup_staged_task(
            &scan,
            &relocated.relative_target,
            &owner.block_id,
        ) {
            details.parent_status_symbol = task.status_symbol;
            details.parent_status_name = task.status_name.clone();
            details.parent_line = task.line_index + 1;
        }
    }
    // An explicit `#type` marker is the authority: its staged field stands.
    // A SubBullet retype reports its own summary; the parent's staged line
    // already carries the field. A marker followed by a named destination
    // still lands (R2): the marker sets X first, then the link merges.
    let mut landing_merge: Option<super::task_theme::AppliedMerge> = None;
    let task_theme = if let Some(summary) = sub_bullet_task_theme {
        Some(summary)
    } else {
        match &parsed.kind {
            CaptureKind::Pomodoro {
                block_id,
                pomodoro_name: Some(selector),
                close: None,
                ..
            } if new_task_link_guard.is_none()
                && note_plan.pomodoro.is_some() =>
            {
                let route = parsed.route.as_deref().ok_or_else(|| {
                    CaptureError::io(
                        "Pomodoro capture invariant failed: route is missing",
                    )
                })?;
                let destination_name = note_plan
                    .pomodoro
                    .as_ref()
                    .and_then(|edit| edit.details.pomodoro_name.as_deref())
                    .map(str::to_string);
                // A10: a destination the same run created retypes the
                // task instead of merging into the entry name.
                let destination_is_new = note_plan
                    .pomodoro
                    .as_ref()
                    .is_some_and(|edit| edit.details.creates_pomodoro);
                let started = note_plan
                    .pomodoro
                    .as_ref()
                    .is_some_and(|edit| edit.start.is_some());
                let landing = task_theme_context.apply_new_task(
                    planner,
                    &target,
                    route,
                    block_id,
                    destination_name.as_deref(),
                    Some(selector.as_str()),
                    destination_is_new,
                    started,
                    warnings,
                )?;
                if let Some(mut landing) = landing {
                    if let Some(clock) = landing.clock.take() {
                        let (start, destination) = note_plan
                            .pomodoro
                            .as_mut()
                            .map(|edit| {
                                (
                                    edit.start.as_mut(),
                                    edit.details
                                        .pomodoro_link_destination
                                        .as_mut(),
                                )
                            })
                            .unwrap_or((None, None));
                        super::meet_event_run::apply_landing_finish(
                            clock,
                            start,
                            destination,
                            warnings,
                        );
                    }
                    if landing.merge.is_some() && marker_theme.is_some() {
                        // Marker authority: keep the marker's field report.
                        if let Some(merge) = landing.merge {
                            if let Some(edit) = note_plan.pomodoro.as_mut() {
                                edit.details.pomodoro_name =
                                    Some(merge.after.clone());
                            }
                            landing_merge = Some(merge);
                        }
                        marker_theme
                    } else {
                        if let Some(merge) = landing.merge {
                            if let Some(edit) = note_plan.pomodoro.as_mut() {
                                edit.details.pomodoro_name =
                                    Some(merge.after.clone());
                            }
                            landing_merge = Some(merge);
                        }
                        if landing.theme.is_some() {
                            block_first_line = landing.task_line;
                            landing.theme
                        } else {
                            marker_theme
                        }
                    }
                } else {
                    marker_theme
                }
            }
            _ => marker_theme,
        }
    };
    if let Some(merge) = landing_merge.as_ref() {
        if let Some(edit) = note_plan.pomodoro.as_mut()
            && let Some(dest) = edit.details.pomodoro_link_destination.as_mut()
        {
            dest.name = Some(merge.after.clone());
            dest.merged = Some(super::batch::MergedPomodoro {
                before: merge.before.clone(),
                after: merge.after.clone(),
                added: vec![merge.added.clone()],
            });
        }
        // Pin the renamed headline for the block tracker (in-place rename).
        // `pomodoro_refs` was taken from `note_plan` before landing, so pin
        // the local vec that the final item returns.
        merge.pin_refs(&mut pomodoro_refs);
    }
    let (dependency_update, dependency_updates) =
        fold_dependency_updates(dependency_summaries);
    dependency_block_refs = relocate_task_block_refs(
        dependency_ctx,
        planner,
        &request.bob_dir,
        dependency_block_refs,
    )?;
    let special = note_plan.pomodoro.as_ref();
    let sub_bullet = note_plan.sub_bullet.as_ref();
    let pomodoro_note = note_plan.pomodoro_note.as_ref();
    let task_block_refs = match &parsed.kind {
        CaptureKind::SubBullet { .. } => {
            if let Some(details) = note_plan.sub_bullet.as_ref() {
                let route_str =
                    parsed.route.as_deref().unwrap_or("").to_string();
                let parent_index = details.parent_line.saturating_sub(1);
                if cfg!(debug_assertions)
                    && let Some(post) = planner.peek_text(&target)
                {
                    let settings = note_tasks::read_settings(&request.bob_dir);
                    let scan = note_tasks::scan(&post, &settings);
                    debug_assert!(
                        scan.task_at(parent_index).is_some(),
                        "sub-bullet parent missing in post-state"
                    );
                }
                vec![TaskBlockRef {
                    target: target.clone(),
                    relative_target: relative_target
                        .to_string_lossy()
                        .into_owned(),
                    route: route_str,
                    line: parent_index,
                    block_id: details.block_id.clone(),
                    role: TaskBlockRole::SubBullet,
                }]
            } else {
                debug_assert!(false, "sub-bullet missing details");
                Vec::new()
            }
        }
        _ => Vec::new(),
    };

    // Keep birth identity separate from task IDs seen only after assigning an
    // ID to an existing task or moving one. The kind guard is the planner's
    // explicit evidence that this item created the task.
    if is_new_task_capture && let Some(block_id) = task_block_id.as_deref() {
        planner.record_created_task(&target, block_id);
    }

    let merge_target_id = merge_in
        .as_ref()
        .and(task_block_id.as_deref())
        .map(str::to_string);
    let output_task_line =
        if matches!(&parsed.kind, CaptureKind::SubBullet { .. })
            && !parsed.body.trim().is_empty()
            && capture_language::req_bullets::ReqHost::from_kind(
                &parsed.kind,
                &parsed.body,
            ) != capture_language::req_bullets::ReqHost::SameLineReq
        {
            capture_block_rows
                .first()
                .map(|row| row.text.clone())
                .unwrap_or_else(|| block_first_line.clone())
        } else {
            block_first_line.clone()
        };
    let mut planned = PlannedCaptureItem {
        result: CaptureItemResult {
            existing_sase_block: None,
            task_edit: None,
            machine: None,
            inferred_route: None,
            snooze: None,
            note_pull: None,
            record_note: None,
            notebook: None,
            requirements: requirement_writes,
            ok: true,
            dry_run: request.dry_run,
            routed: parsed.route.is_some(),
            route_label: parsed
                .route
                .as_deref()
                .map(route_label)
                .unwrap_or_default(),
            route: parsed.route,
            relative_target: relative_target.to_string_lossy().into_owned(),
            target: target.display().to_string(),
            text: parsed.body,
            task_line: output_task_line,
            task_theme,
            type_relocation: sub_bullet_type_relocation,
            kind: kind_label,
            fanout: None,
            created,
            scheduled,
            priority: priority.as_ref().map(|resolved| resolved.value.clone()),
            priority_label: priority
                .as_ref()
                .map(|resolved| resolved.label.clone()),
            fresh: fresh_stamp.as_ref().map(|(date, _)| date.clone()),
            fresh_lane: fresh_stamp.as_ref().map(|(_, lane)| lane.clone()),
            placement: note_plan.placement,
            sub_bullets: sub_bullet_lines,
            notes: Vec::new(),
            drawers: Vec::new(),
            clip: clip_output,
            clips,
            schedule_log,
            block_id: task_block_id
                .or_else(|| {
                    special.as_ref().map(|edit| edit.details.block_id.clone())
                })
                .or_else(|| sub_bullet.and_then(|edit| edit.block_id.clone())),
            day_file: special
                .as_ref()
                .map(|edit| edit.details.day_file.clone())
                .or_else(|| pomodoro_note.map(|note| note.day_file.clone()))
                .or(close_day_file),
            block_link: special
                .as_ref()
                .map(|edit| edit.details.block_link.clone()),
            pomodoro_link_placement: special
                .as_ref()
                .map(|edit| edit.details.pomodoro_link_placement),
            parent_line: sub_bullet
                .map(|edit| edit.parent_line)
                .or_else(|| pomodoro_note.map(|note| note.pomodoro_line)),
            parent_text: sub_bullet
                .map(|edit| edit.parent_text.clone())
                .or_else(|| {
                    pomodoro_note.map(|note| note.pomodoro_text.clone())
                }),
            drawer: sub_bullet.and_then(|edit| edit.drawer.clone()),
            task_line_todos: Default::default(),
            marks: Vec::new(),
            preview_rows,
            parent_status_symbol: sub_bullet
                .map(|edit| edit.parent_status_symbol),
            parent_status_name: sub_bullet
                .map(|edit| edit.parent_status_name.clone()),
            toggle_direction: None,
            previous_task_line: sub_bullet_previous,
            status_symbol: None,
            status_name: None,
            previous_status_symbol: None,
            previous_status_name: None,
            pomodoro_name: special
                .as_ref()
                .and_then(|edit| edit.details.pomodoro_name.clone()),
            creates_pomodoro: special
                .as_ref()
                .map(|edit| edit.details.creates_pomodoro),
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: None,
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: None,
            pomodoro_link_action: None,
            pomodoro_link_source: None,
            pomodoro_link_destination: special.as_ref().and_then(|edit| {
                edit.details.pomodoro_link_destination.clone()
            }),
            project_note: None,
            pomodoro_start: special
                .as_ref()
                .and_then(|edit| edit.start.clone()),
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            pomodoro_reset: None,
            dependency_update,
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            toggle_task_description: None,
            r#ref: None,
            gmail: Vec::new(),
            link_guard: new_task_link_guard,
            dropped_dependencies: Vec::new(),
            blocks_line_updates,
            minted_dependent_block_id,
            dependency_updates,
            minted_blocker_block_id,
            relation_updates,
            relation_cancels,
            relation_completes,
            relation_merge_output,
            transfer_move_output: super::transfer::TransferMoveOutput {
                absorbed_plain_link_output: AbsorbedPlainLinkOutput {
                    absorbed_plain_links,
                },
                ..Default::default()
            },
            linked_from_line_updates,
            minted_relation_block_ids,
            mirror_skipped,
            list: None,
            relation_label_hides: Vec::new(),
            relation_successors: Vec::new(),
            relation_held: Vec::new(),
            relation_check: None,
            relation_groups: Vec::new(),
        },
        clip_plans: into_clip_plans(clip_sites),
        pomodoro_refs,
        task_block_refs: {
            let mut refs = task_block_refs;
            refs.extend(dependency_block_refs);
            refs.extend(close_task_block_refs);
            refs
        },
        project_move_landings: Vec::new(),
        req_owners: close_req_owners,
        req_closing: None,
    };

    if let (Some(clause), Some(block_id)) =
        (merge_in.as_ref(), merge_target_id.as_deref())
    {
        let execution = super::merge_in::execute(
            request,
            parsed_item.index + 1,
            clause,
            planner,
            dependency_ctx,
            warnings,
            &target,
            block_id,
        )?;
        planned.result.task_line = execution.target_line;
        planned.result.block_id = Some(execution.target_block_id);
        planned.result.block_link = Some(execution.target_block_link);
        planned
            .result
            .relation_merge_output
            .merges
            .extend(execution.output.merges);
        planned
            .result
            .relation_merge_output
            .offer_rows
            .extend(execution.output.offer_rows);
        planned
            .result
            .relation_merge_output
            .merge_line_origins
            .extend(execution.output.merge_line_origins);
        planned.result.transfer_move_output.repaired_files =
            execution.repaired_files;
        planned.task_block_refs.extend(execution.task_block_refs);
    }
    Ok(planned)
}

pub(super) fn item_roll_seed(base: u64, item_index: usize) -> u64 {
    base.wrapping_add((item_index as u64).wrapping_mul(0x9E3779B97F4A7C15))
}

/// Earliest-item ownership for note pulls: every offer key already owned
/// by an earlier draft item across all successor classes, plus final
/// `(note_path, block_id)` identities so a selected predecessor that
/// minted an ID still owns its row after minting.
fn note_pull_earlier_ownership(
    earlier_items: &[PlannedCaptureItem],
) -> (
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<(PathBuf, String)>,
) {
    let mut keys = std::collections::BTreeSet::new();
    let mut block_ids = std::collections::BTreeSet::new();
    for item in earlier_items {
        for row in super::output::all_offer_rows(&item.result) {
            if let Some(offer) = row.offer.as_ref() {
                keys.insert(offer.key.clone());
            }
            if !row.block_id.is_empty() {
                block_ids.insert((
                    PathBuf::from(&row.note_path),
                    row.block_id.clone(),
                ));
            }
        }
    }
    (keys, block_ids)
}

/// Join the capture line with its child rows (authored bullets with their
/// line-owned clip rows already spliced in), the parent line's clip rows,
/// and its schedule log lines, in note order: the captured line first, then
/// what the user typed beneath it, then the parent's clipboard children,
/// and the schedule log last since it documents the whole block above it.
pub(super) fn assemble_capture_block(
    capture_line: &str,
    child_rows: &[BlockRow],
    parent_clip_rows: &[BlockRow],
    schedule_log_lines: Option<&[String]>,
) -> Vec<BlockRow> {
    let mut rows =
        vec![BlockRow::new(capture_line, output::PreviewRowRole::Parent)];
    rows.extend(child_rows.iter().cloned());
    rows.extend(parent_clip_rows.iter().cloned());
    if let Some(schedule_log_lines) = schedule_log_lines {
        rows.extend(rows_with_role(
            schedule_log_lines,
            output::PreviewRowRole::Log,
        ));
    }
    rows
}

/// Carry authored and clipboard provenance through the new-task
/// canonicalization pass; see [`roles_after_reorder`]. Canonicalization-only
/// rows such as a new Notes header are managed.
fn preview_rows_after_reorder(
    before: &str,
    after: &str,
    source_roles: &[output::PreviewRowRole],
) -> Vec<output::PreviewRowJson> {
    match roles_after_reorder(before, after, source_roles) {
        Some(roles) => output::PreviewRowJson::from_block(after, &roles),
        None => Vec::new(),
    }
}

pub(super) fn resolve_new_task_drawer_bullets(
    sub_bullets: &[AuthoredSubBullet],
    bob_dir: &Path,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<Vec<AuthoredSubBullet>, CaptureError> {
    if sub_bullets.iter().all(|item| item.drawer.is_none()) {
        return Ok(sub_bullets.to_vec());
    }
    let catalog =
        capture_drawers::load_drawer_catalog(bob_dir).unwrap_or_default();
    let mut groups: Vec<(AuthoredSubBullet, Vec<AuthoredSubBullet>)> =
        Vec::new();
    let mut key_at: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for (start, end) in
        crate::native::capture_language::drawer_bullet_groups(sub_bullets)
    {
        let first = sub_bullets[start].clone();
        let nested = sub_bullets[start + 1..end].to_vec();
        let Some(selector) = first.drawer.clone() else {
            groups.push((first, nested));
            continue;
        };
        let resolved = capture_drawers::resolve_drawer_for_write(
            &[],
            &selector.text,
            selector.exact,
            &catalog,
            "",
            None,
            capture_drawers::DrawerScope::Task,
        )
        .map_err(|error| CaptureError::usage_code(error.message, error.code))?;
        if let Some(message) = resolved.warning {
            warnings.push(CaptureWarning::Structured(
                StructuredCaptureWarning {
                    code: "drawer_near_catalog",
                    label: None,
                    count: None,
                    message,
                },
            ));
        }
        let title = match resolved.outcome {
            capture_drawers::DrawerResolveOutcome::Existing { drawer } => {
                drawer.title
            }
            capture_drawers::DrawerResolveOutcome::Create { title, .. } => {
                title
            }
        };
        let key = capture_drawers::drawer_key(&title);
        if let Some(&at) = key_at.get(&key) {
            groups[at].1.extend(nested);
            // A repeated header's own `%c` still lands among that drawer's
            // entries: it becomes a slot one level below the kept header,
            // right after the entries it brought along.
            if first.clip.is_some() {
                groups[at].1.push(merged_drawer_clip_carrier(first));
            }
            continue;
        }
        let mut header = first;
        // Writers emit bold headers and keep the spelling chosen by the
        // shared place resolver.
        header.body = capture_drawers::drawer_header_body(&title);
        key_at.insert(key, groups.len());
        groups.push((header, nested));
    }
    let mut out = Vec::new();
    for (header, nested) in groups {
        out.push(header);
        out.extend(nested);
    }
    Ok(out)
}

/// The slot that carries a merged-away drawer header's `%c` into the kept
/// drawer: no text of its own, one level below the header, keeping the
/// header's request and source identity.
fn merged_drawer_clip_carrier(header: AuthoredSubBullet) -> AuthoredSubBullet {
    let depth = capture_language::AuthoredDepth::from_level(
        header.depth.level().saturating_add(1),
    )
    .unwrap_or(header.depth);
    AuthoredSubBullet {
        body: String::new(),
        depth,
        task_id: None,
        move_task: None,
        move_choice: None,
        drawer: None,
        req: None,
        clip: header.clip,
        source: header.source,
        slot: true,
        relationships: None,
        draft_row: None,
        row_id: None,
    }
}

/// Render each admitted top-level requirement and its complete authored
/// subtree as a relative block for `insert_reqs`. A requirement's own clip
/// rows (the screenshot draft `- [ ] Fix issue %c`) and its children's
/// clip rows splice into that subtree, so they stay the requirement's
/// notes.
fn render_existing_req_groups(
    sub_bullets: &[AuthoredSubBullet],
    clip_sites: &[PlannedClipSite],
    indent_unit: &str,
    placed: &mut HashSet<usize>,
) -> Result<Vec<Vec<BlockRow>>, CaptureError> {
    let mut blocks = Vec::new();
    for (start, end) in capture_language::drawer_bullet_groups(sub_bullets) {
        let group = &sub_bullets[start..end];
        let Some(root) = group.first() else {
            continue;
        };
        if root.req.is_none() {
            continue;
        }
        let root_depth = root.depth.level();
        let owned = sites_owned_by(group, clip_sites);
        placed.extend(owned.iter().filter_map(
            |planned| match planned.site.owner {
                ClipSiteOwner::Child { ordinal } => Some(ordinal),
                ClipSiteOwner::Parent => None,
            },
        ));
        let rows = assemble_rows_with_sites(group, &owned, |bullet| {
            let units =
                usize::from(bullet.depth.level().saturating_sub(root_depth));
            format!("{}- {}", indent_unit.repeat(units), bullet.body.trim())
        })?;
        blocks.push(rows);
    }
    Ok(blocks)
}

/// One block a multi-note item files under its existing task: an authored
/// note with its clip rows in place, or a slot's / the header's clip rows
/// alone.
pub(super) struct MultiNoteBlock {
    pub(super) text: String,
    pub(super) rows: Vec<BlockRow>,
    pub(super) clip_only: bool,
}

impl MultiNoteBlock {
    fn clip_only(lines: Vec<String>) -> Self {
        Self {
            text: String::new(),
            rows: rows_with_role(&lines, output::PreviewRowRole::Clip),
            clip_only: true,
        }
    }
}

/// The rows a child site planned, for a slot or a drawer title whose
/// clip files as its own block.
fn child_site_lines(
    clip_sites: &[PlannedClipSite],
    ordinal: usize,
    placed: &mut HashSet<usize>,
) -> Result<Vec<String>, CaptureError> {
    let planned = clip_sites
        .iter()
        .find(|planned| planned.site.owner == ClipSiteOwner::Child { ordinal })
        .ok_or_else(|| {
            CaptureError::io(format!(
                "clip placement invariant failed: the `%c` on child {ordinal} was not planned"
            ))
        })?;
    if !placed.insert(ordinal) {
        return Err(CaptureError::io(format!(
            "clip placement invariant failed: the `%c` on child {ordinal} was placed twice"
        )));
    }
    Ok(planned.plan.output.lines.clone())
}

/// One multi-note block rooted at `group[0]`: a slot files its clip rows
/// in place; otherwise the note and its nested bullets render relative to
/// the root, with every owned site spliced after its anchor's subtree.
/// An empty non-slot root files nothing, as before.
pub(super) fn multi_note_block(
    group: &[AuthoredSubBullet],
    clip_sites: &[PlannedClipSite],
    indent_unit: &str,
    placed: &mut HashSet<usize>,
) -> Result<Option<MultiNoteBlock>, CaptureError> {
    let Some(root) = group.first() else {
        return Ok(None);
    };
    if root.slot {
        let ordinal = root
            .source
            .as_ref()
            .map(|source| source.ordinal)
            .ok_or_else(|| {
                CaptureError::io(
                    "clip placement invariant failed: a slot carries no source",
                )
            })?;
        return Ok(Some(MultiNoteBlock::clip_only(child_site_lines(
            clip_sites, ordinal, placed,
        )?)));
    }
    let text = root.body.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let base = root.depth.level();
    let bullets = group
        .iter()
        .filter(|bullet| bullet.slot || !bullet.body.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>();
    let owned = sites_owned_by(&bullets, clip_sites);
    placed.extend(owned.iter().filter_map(
        |planned| match planned.site.owner {
            ClipSiteOwner::Child { ordinal } => Some(ordinal),
            ClipSiteOwner::Parent => None,
        },
    ));
    let rows = assemble_rows_with_sites(&bullets, &owned, |bullet| {
        let units = usize::from(bullet.depth.level().saturating_sub(base));
        format!("{}- {}", indent_unit.repeat(units), bullet.body.trim())
    })?;
    Ok(Some(MultiNoteBlock {
        text: text.to_string(),
        rows,
        clip_only: false,
    }))
}

/// Notes, drawers, and the first parent details a multi-note item has
/// filed so far, in draft order.
#[derive(Default)]
struct MultiNoteFiling {
    notes: Vec<crate::native::capture::SubBulletNoteJson>,
    /// Print-only requirement blocks with clip rows; they lead the human
    /// preview because requirements file first.
    requirement_previews: Vec<crate::native::capture::SubBulletNoteJson>,
    drawers: Vec<DrawerJson>,
    seen_drawer_keys: std::collections::BTreeSet<String>,
    first_parent_line: Option<usize>,
    first_parent_text: Option<String>,
    first_parent_status_symbol: Option<char>,
    first_parent_status_name: Option<String>,
    first_block_id: Option<String>,
    first_placement: Option<Placement>,
}

impl MultiNoteFiling {
    fn record_parent(&mut self, plan: &CaptureWritePlan) {
        if self.first_parent_line.is_none() {
            if let Some(details) = plan.sub_bullet.as_ref() {
                self.first_parent_line = Some(details.parent_line);
                self.first_parent_text = Some(details.parent_text.clone());
                self.first_parent_status_symbol =
                    Some(details.parent_status_symbol);
                self.first_parent_status_name =
                    Some(details.parent_status_name.clone());
                self.first_block_id = details.block_id.clone();
                self.first_placement = Some(plan.placement);
            }
        } else if self.first_placement.is_none() {
            self.first_placement = Some(plan.placement);
        }
    }

    fn file(
        &mut self,
        plan: &CaptureWritePlan,
        block: MultiNoteBlock,
        capture_block: &str,
    ) {
        self.record_parent(plan);
        let drawer = plan.sub_bullet.as_ref().and_then(|d| d.drawer.clone());
        if let Some(drawer_info) = drawer.as_ref()
            && self.seen_drawer_keys.insert(drawer_info.key.clone())
        {
            self.drawers.push(drawer_info.clone());
        }
        let roles = block.rows.iter().map(|row| row.role).collect::<Vec<_>>();
        let rows = output::PreviewRowJson::from_block(capture_block, &roles);
        // JSON keeps reporting the authored note only; clip rows reach
        // the wire through `clips[]` and the `task_blocks` diff.
        let (task_line, sub_bullets) = if block.clip_only {
            (String::new(), Vec::new())
        } else {
            let mut authored = block
                .rows
                .iter()
                .filter(|row| row.role != output::PreviewRowRole::Clip)
                .map(|row| row.text.clone());
            let task_line = authored.next().unwrap_or_default();
            (task_line, authored.collect())
        };
        self.notes.push(crate::native::capture::SubBulletNoteJson {
            text: block.text,
            task_line,
            sub_bullets,
            drawer,
            rows,
            print_only: block.clip_only,
        });
    }

    /// Show a requirement block that carries clip rows in the human
    /// preview, in filing order. Requirements report through
    /// `requirements`, so the entry never reaches the wire.
    fn preview_requirement(&mut self, rows: &[BlockRow]) {
        if rows
            .iter()
            .all(|row| row.role != output::PreviewRowRole::Clip)
        {
            return;
        }
        let block = block_text(rows);
        let roles = rows.iter().map(|row| row.role).collect::<Vec<_>>();
        self.requirement_previews.push(
            crate::native::capture::SubBulletNoteJson {
                text: String::new(),
                task_line: String::new(),
                sub_bullets: Vec::new(),
                drawer: None,
                rows: output::PreviewRowJson::from_block(&block, &roles),
                print_only: true,
            },
        );
    }
}

/// Render an admitted same-line requirement plus every authored child.
/// The requirement line's own clipboard rows nest under it after all of its
/// authored children; a child's site follows that child's subtree, and a
/// slot fills its own place, so the vault bytes match the human preview.
fn render_same_line_req_block(
    item_body: &str,
    sub_bullets: &[AuthoredSubBullet],
    clip_sites: &[PlannedClipSite],
    indent_unit: &str,
) -> Result<String, CaptureError> {
    let mut rows = vec![BlockRow::new(
        format!("- {}", item_body.trim()),
        output::PreviewRowRole::Parent,
    )];
    rows.extend(assemble_child_rows(sub_bullets, clip_sites, |bullet| {
        format!(
            "{}- {}",
            indent_unit.repeat(bullet.depth.indent_units()),
            bullet.body.trim()
        )
    })?);
    rows.extend(rows_with_role(
        parent_site_lines(clip_sites),
        output::PreviewRowRole::Clip,
    ));
    Ok(block_text(&rows))
}

pub(super) fn capture_kind_label(kind: &CaptureKind) -> &'static str {
    match kind {
        CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => "task",
        CaptureKind::Transfer { destination, .. } => match destination.kind {
            capture_language::transfer::TransferDestinationKind::Note => {
                "task_move"
            }
            _ => "task_merge",
        },
        CaptureKind::Bullet { .. } => "bullet",
        CaptureKind::Pomodoro { .. } => "pomodoro_task",
        CaptureKind::SubBullet { .. } => "sub_bullet",
        CaptureKind::PomodoroNote => "pomodoro_note",
        CaptureKind::ProjectNote { .. } => "project_note",
        CaptureKind::TaskToggle { .. } => "task_toggle",
        CaptureKind::TaskTag { .. } => "task_tag",
        CaptureKind::TaskSaseBlock { .. } => "task_sase_block",
        CaptureKind::PomodoroAdjust { .. } => "pomodoro_adjust",
        CaptureKind::PomodoroShift { .. } => "pomodoro_shift",
        CaptureKind::PomodoroSplit { .. } => "pomodoro_split",
        CaptureKind::PomodoroMerge { .. } => "pomodoro_merge",
        CaptureKind::PomodoroLink { .. } => "pomodoro_link",
        CaptureKind::PomodoroClose { .. } => "pomodoro_close",
        CaptureKind::PomodoroStart { .. } => "pomodoro_start",
        CaptureKind::PomodoroPast { .. } => "pomodoro_past",
        CaptureKind::TaskComplete { .. } => "task_complete",
        CaptureKind::Ref(_) => "ref",
        CaptureKind::NotePull { .. } => "note_pull",
        CaptureKind::RecordNote { .. } => "record_note",
        CaptureKind::RecordUpdate { .. } => "record_update",
        CaptureKind::NotebookNote { .. } => "notebook_note",
        CaptureKind::NotebookSubNote { .. } => "notebook_sub_note",
        CaptureKind::NotebookCreate { .. } => "notebook_create",
    }
}

pub(super) fn date_string(date: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

pub(crate) fn scheduled_date_string(
    today: NaiveDate,
    offset_days: u64,
) -> Result<String, CaptureError> {
    let scheduled =
        today
            .checked_add_days(Days::new(offset_days))
            .ok_or_else(|| {
                CaptureError::usage("scheduled offset is out of range")
            })?;
    Ok(date_string(scheduled))
}

/// A resolved `%p<N>` level: its field name/value/label plus the level's
/// roll window and, when the date was actually rolled, the chosen offset.
pub(super) struct ResolvedPriority {
    pub(super) name: String,
    pub(super) value: String,
    pub(super) label: String,
    pub(super) min_days: u64,
    pub(super) max_days: u64,
    pub(super) rolled_offset: Option<u64>,
}

/// Resolve a `%p<N>` level. The rolled offset is only computed when no
/// explicit `%s<N>` offset is present, since an explicit offset always wins
/// the scheduled date.
pub(super) fn resolve_priority(
    number: u64,
    explicit_scheduled_offset: Option<u64>,
    roll_seed: u64,
    config_path: Option<&Path>,
) -> Result<ResolvedPriority, CaptureError> {
    let path = config_path
        .map(Path::to_path_buf)
        .unwrap_or_else(config::config_path);
    let property =
        config::load_priority_property(&path).map_err(|error| match error {
            config::ConfigError::Read(message) => CaptureError::io(message),
            config::ConfigError::Invalid(message) => {
                CaptureError::usage(message)
            }
        })?;
    let level = property
        .level(number)
        .ok_or_else(|| CaptureError::usage(property.level_error(number)))?;
    let rolled_offset = explicit_scheduled_offset
        .is_none()
        .then(|| level.roll_offset(roll_seed));
    Ok(ResolvedPriority {
        name: property.name().to_string(),
        value: level.value().to_string(),
        label: level.label().to_string(),
        min_days: level.min_days(),
        max_days: level.max_days(),
        rolled_offset,
    })
}

fn typed_relationship_phrase(parsed: &ParsedCaptureText) -> String {
    let mut parts = Vec::new();
    if !parsed.dependencies.is_empty() {
        parts.push("'&'");
    }
    if !parsed.blocked_tasks.is_empty() {
        parts.push("'*'");
    }
    if parsed
        .relations
        .iter()
        .any(|relation| relation.direction == RelationDirection::To)
    {
        parts.push("'~'");
    }
    if parsed
        .relations
        .iter()
        .any(|relation| relation.direction == RelationDirection::From)
    {
        parts.push("'~~'");
    }
    match parts.as_slice() {
        [] => "task dependencies".to_string(),
        [one] => (*one).to_string(),
        [a, b] => format!("{a} and {b}"),
        _ => {
            let (last, rest) = parts.split_last().expect("len>=3");
            format!("{} and {last}", rest.join(", "))
        }
    }
}

fn close_star_marker(parsed: &ParsedCaptureText) -> String {
    match &parsed.kind {
        CaptureKind::Pomodoro { block_id, .. } => {
            let route = parsed.route.as_deref().unwrap_or("route");
            format!("@{route}:{block_id}=x")
        }
        _ => parsed
            .route
            .as_deref()
            .map(|route| format!("@{route}:id=x"))
            .unwrap_or_else(|| "@route:id=x".to_string()),
    }
}

/// Read one staged task line for `#type` retype previous tracking: the
/// original line before the marker stages its field edit.
fn read_staged_task_line(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    target: &Path,
    route: &str,
    block_id: &str,
) -> Result<String, CaptureError> {
    let contents = planner.read_existing(target)?;
    let settings = note_tasks::read_settings(bob_dir);
    let scan = note_tasks::scan(&contents, &settings);
    let task = scan
        .lookup_capture_task(route, block_id)
        .map_err(CaptureError::io)?;
    line_text_at(&contents, task.line_index).map(str::to_string)
}

/// Existing-task relationship with no body, authored children, or
/// extra capture kind: write the edge only.
fn relationship_only_existing_owner(
    parsed: &ParsedCaptureText,
) -> Option<ParsedDependencyTarget> {
    // A header `%c` (or `--clip`) files clipboard notes on the owner, so
    // the item writes notes too and plans through the clipboard-notes path.
    if !parsed.body.trim().is_empty()
        || !parsed.sub_bullets.is_empty()
        || parsed.has_clip_site()
    {
        return None;
    }
    let target = parsed.dependency_target.as_ref()?;
    if target.kind != ParsedDependencyTargetKind::ExistingTask {
        return None;
    }
    match &parsed.kind {
        CaptureKind::TaskToggle { .. }
        | CaptureKind::PomodoroLink { .. }
        | CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId(_),
            ..
        } => Some(target.clone()),
        _ => None,
    }
}

/// Stamp the rendered note rows for a task that predates this draft. Task
/// birth identity survives moves and merges in the batch planner; the
/// original file snapshot distinguishes a newly created project note from
/// an existing one after earlier items have staged writes.
#[allow(clippy::too_many_arguments)]
fn stamp_capture_note_block(
    planner: &mut CaptureBatchPlanner,
    target: &Path,
    sub_bullet_target: &SubBulletTarget,
    rows: &[BlockRow],
    bodyless_clip: bool,
    now: chrono::NaiveDateTime,
    task_settings: &note_tasks::NoteTaskSettings,
    record_context: &mut super::super::capture_record::CaptureRecordContext,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<Vec<BlockRow>, CaptureError> {
    if planner.loaded_texts(target).is_none() {
        let _ = planner.current_contents(target)?;
    }
    let Some((_, current)) = planner.loaded_texts(target) else {
        return Ok(rows.to_vec());
    };
    if sub_bullet::owner_born_in_draft(
        planner,
        target,
        sub_bullet_target,
        task_settings,
    )? {
        return Ok(rows.to_vec());
    }
    let gmail_folder = &task_settings.gmail_folder;
    let clip_indent = bodyless_clip
        .then(|| {
            rows.iter()
                .filter(|row| row.role == output::PreviewRowRole::Clip)
                .filter_map(|row| {
                    let indent = sub_bullet::leading_whitespace(&row.text);
                    row.text[indent.len()..].starts_with("- ").then_some(indent)
                })
                .min_by_key(|indent| indent.len())
        })
        .flatten();
    let stamp_rows = if let Some(indent) = clip_indent {
        rows.iter()
            .map(|row| {
                if row.role == output::PreviewRowRole::Clip
                    && row.text.starts_with(indent)
                {
                    let relative = &row.text[indent.len()..];
                    if relative.starts_with("- ") {
                        return BlockRow::new(relative, row.role);
                    }
                }
                row.clone()
            })
            .collect::<Vec<_>>()
    } else {
        rows.to_vec()
    };
    if !sub_bullet::note_block_needs_stamp(&stamp_rows, gmail_folder) {
        return Ok(rows.to_vec());
    }

    let agent = super::record_note::batch_agent(record_context, warnings);
    if let Some(agent) = agent.as_ref() {
        record_context.note_signed(agent);
    }
    // Agent runs always sign, so only a human run reads the owner's birth.
    let birth = if agent.is_none() {
        capture_note_owner_birth(
            &current,
            sub_bullet_target,
            now,
            task_settings,
        )
    } else {
        None
    };
    let mut stamped = sub_bullet::stamp_note_block(
        &stamp_rows,
        &task_log_stamp(now),
        agent.as_ref().map(|agent| agent.name.as_str()),
        birth,
        gmail_folder,
    );
    if let Some(indent) = clip_indent {
        for (original, stamped_row) in rows.iter().zip(&mut stamped) {
            if original.role == output::PreviewRowRole::Clip
                && original.text.starts_with(indent)
                && original.text[indent.len()..].starts_with("- ")
                && stamped_row.text.starts_with("- ")
            {
                stamped_row.text = format!("{indent}{}", stamped_row.text);
            }
        }
    }
    Ok(stamped)
}

/// The recorded birth minute of the task a capture note block targets, for
/// the note-stamp gate. The gate can only fire when the target already
/// holds this draft's `created_at` minute, so the common capture skips the
/// task scan behind one substring check.
fn capture_note_owner_birth(
    current: &str,
    sub_bullet_target: &SubBulletTarget,
    now: chrono::NaiveDateTime,
    task_settings: &note_tasks::NoteTaskSettings,
) -> Option<chrono::NaiveDateTime> {
    if !current.contains(&crate::native::task_fields::format_local_minute(now))
    {
        return None;
    }
    let scan = note_tasks::scan(current, task_settings);
    let task = match sub_bullet_target {
        SubBulletTarget::BlockId(block_id) => {
            match scan.by_block_id(block_id) {
                note_tasks::BlockIdLookup::Found(task) => task,
                _ => return None,
            }
        }
        SubBulletTarget::Ref { line, digest } => {
            match scan.by_ref(*line, digest) {
                note_tasks::RefLookup::Found(task) => task,
                _ => return None,
            }
        }
    };
    let line = line_spans(current).get(task.line_index)?.text;
    crate::native::note_stamp::task_birth_minute(line)
}

/// File the child bullets carried by a non-close existing-task link through
/// the same multi-note planner used by `@route+id`. Planning this after the
/// link means note placement sees the staged post-link task, while the batch
/// still commits both writes atomically.
#[allow(clippy::too_many_arguments)]
fn plan_link_note_bullets(
    request: &CaptureRequest,
    parsed: &ParsedCaptureText,
    parsed_index: usize,
    block_id: &str,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    task_settings: &note_tasks::NoteTaskSettings,
    warnings: &mut Vec<CaptureWarning>,
    record_context: &mut super::super::capture_record::CaptureRecordContext,
    dependency_ctx: &mut DependencyContext,
    task_theme_context: &mut CaptureTaskThemeContext,
    link_plan: &mut PlannedCaptureItem,
    clip: MultiNoteClip<'_>,
    preview_marks: &mut PreviewMarks,
) -> Result<(), CaptureError> {
    // A header `%c` (or `--clip`) files clip notes on the linked task even
    // without authored bullets.
    if parsed.sub_bullets.is_empty()
        && !parsed.has_clip_site()
        && request.forced_clip.is_none()
    {
        return Ok(());
    }

    let mut note_item = parsed.clone();
    note_item.body.clear();
    note_item.kind = CaptureKind::SubBullet {
        target: SubBulletTarget::BlockId(block_id.to_string()),
        section: None,
    };
    note_item.scheduled_offset = None;
    note_item.priority_level = None;
    note_item.snooze = None;
    note_item.dependencies.clear();
    note_item.blocked_tasks.clear();
    note_item.relations.clear();
    note_item.dependency_target = None;
    // A free `#type` on the link was already applied before linking.
    note_item.type_marker = None;
    note_item.merge_in = None;

    let notes_plan = plan_multi_note_sub_bullet_item(
        request,
        note_item,
        parsed_index,
        now,
        today,
        planner,
        task_settings,
        warnings,
        record_context,
        dependency_ctx,
        task_theme_context,
        None,
        clip,
        preview_marks,
    )?;
    link_plan.result.notes = notes_plan.result.notes;
    link_plan.result.drawers = notes_plan.result.drawers;
    link_plan.result.drawer = notes_plan.result.drawer;
    link_plan
        .result
        .requirements
        .extend(notes_plan.result.requirements);
    link_plan.result.parent_line = notes_plan.result.parent_line;
    link_plan.result.parent_text = notes_plan.result.parent_text;
    link_plan.result.parent_status_symbol =
        notes_plan.result.parent_status_symbol;
    link_plan.result.parent_status_name = notes_plan.result.parent_status_name;
    link_plan.result.clip = notes_plan.result.clip;
    link_plan.result.clips = notes_plan.result.clips;
    link_plan.clip_plans.extend(notes_plan.clip_plans);
    link_plan.task_block_refs.extend(notes_plan.task_block_refs);
    link_plan.pomodoro_refs.extend(notes_plan.pomodoro_refs);
    Ok(())
}

/// N for a `*` pass: an existing `@route+id` owner, else the new task
/// this item just inserted (typed or minted `^id`).
fn star_owner_ref(
    parsed: &ParsedCaptureText,
    relative_target: &Path,
    task_block_id: Option<&str>,
    minted_dependent: Option<&MintedDependentBlockIdJson>,
    minted_blocker: Option<&MintedDependentBlockIdJson>,
) -> Result<DependentRef, CaptureError> {
    if let Some(target) = parsed.dependency_target.as_ref()
        && target.kind == ParsedDependencyTargetKind::ExistingTask
    {
        return match (target.route.as_deref(), target.block_id.as_deref()) {
            (Some(route), Some(block_id)) => {
                Ok(DependentRef::from_route(route, block_id))
            }
            _ => Err(CaptureError::io(
                "star capture invariant failed: existing owner without route and block ID",
            )),
        };
    }
    let block_id = task_block_id
        .map(str::to_string)
        .or_else(|| minted_dependent.map(|minted| minted.block_id.clone()))
        .or_else(|| minted_blocker.map(|minted| minted.block_id.clone()))
        .ok_or_else(|| {
            CaptureError::io(
                "star capture invariant failed: blocker has no block ID",
            )
        })?;
    Ok(DependentRef {
        relative: relative_target.to_path_buf(),
        block_id,
    })
}

pub(super) fn relative_target(route: Option<&str>) -> PathBuf {
    route
        .map(|route| PathBuf::from(route_label(route)))
        .unwrap_or_else(|| PathBuf::from(INBOX_FILE))
}

pub(crate) fn inbox_route() -> &'static str {
    INBOX_FILE.strip_suffix(".md").unwrap_or(INBOX_FILE)
}

pub(crate) fn route_label(route: &str) -> String {
    format!("{route}.md")
}

/// A newly captured task line, stamped with its birth minute through
/// [`stamp_birth`] after every field is in place.
pub(crate) fn format_task_line(
    body: &str,
    created: &str,
    birth: Option<NaiveDateTime>,
    priority: Option<(&str, &str)>,
    scheduled: Option<&str>,
) -> String {
    format_task_line_with_status(
        " ", body, created, birth, priority, scheduled, None,
    )
}

pub(super) fn format_bullet_line(
    body: &str,
    created: &str,
    priority: Option<(&str, &str)>,
    scheduled: Option<&str>,
) -> String {
    let mut line = format!("- {body} [created::{created}]");
    append_priority_property(&mut line, priority);
    append_scheduled_property(&mut line, scheduled);
    line
}

pub(super) fn format_sub_bullet_line(
    body: &str,
    priority: Option<(&str, &str)>,
    scheduled: Option<&str>,
) -> String {
    let mut line = format!("- {body}");
    append_priority_property(&mut line, priority);
    append_scheduled_property(&mut line, scheduled);
    line
}

pub(super) fn format_pomodoro_task_line(
    body: &str,
    created: &str,
    birth: Option<NaiveDateTime>,
    priority: Option<(&str, &str)>,
    scheduled: Option<&str>,
    block_id: &str,
) -> String {
    format_task_line_with_status(
        "*",
        body,
        created,
        birth,
        priority,
        scheduled,
        Some(block_id),
    )
}

/// The shared new-task builder: `default_status` unless a schedule makes
/// it `[?]`, then `created`, priority, schedule, and the block ID, and
/// last the witness-rule birth companion (docs/task-instants.md).
pub(super) fn format_task_line_with_status(
    default_status: &str,
    body: &str,
    created: &str,
    birth: Option<NaiveDateTime>,
    priority: Option<(&str, &str)>,
    scheduled: Option<&str>,
    block_id: Option<&str>,
) -> String {
    let status = capture_task_status(default_status, scheduled);
    let mut line = format!("- [{status}] #task {body} [created::{created}]");
    append_priority_property(&mut line, priority);
    append_scheduled_property(&mut line, scheduled);
    if let Some(block_id) = block_id {
        append_block_id(&mut line, block_id);
    }
    stamp_birth(&line, birth)
}

pub(super) fn capture_task_status<'a>(
    default: &'a str,
    scheduled: Option<&str>,
) -> &'a str {
    if scheduled.is_some() {
        "?"
    } else {
        default
    }
}

pub(super) fn append_priority_property(
    line: &mut String,
    priority: Option<(&str, &str)>,
) {
    if let Some((property, value)) = priority {
        line.push_str(&format!(" [{property}::{value}]"));
    }
}

pub(super) fn append_scheduled_property(
    line: &mut String,
    scheduled: Option<&str>,
) {
    if let Some(scheduled) = scheduled {
        line.push_str(&format!(" [scheduled::{scheduled}]"));
    }
}

pub(super) fn append_block_id(line: &mut String, block_id: &str) {
    line.push_str(&format!(" ^{block_id}"));
}

/// Whether this parsed item is the multi-note form: a note-less
/// `@route+id` (or `@route+id#drawer`) with at least one first-level
/// bullet, or a header-only `%c` (or `--clip`) whose `&`, `*`, or `~`
/// keep the target as owner (`@route+id &dep %c`). Forced destinations
/// keep their old single-note behavior.
fn is_multi_note_capture(
    parsed: &ParsedCaptureText,
    request: &CaptureRequest,
) -> bool {
    if request.forced_sub_bullet_target.is_some()
        || request.forced_route.is_some()
        || request.forced_section.is_some()
        || request.forced_drawer.is_some()
    {
        return false;
    }
    let CaptureKind::SubBullet { .. } = &parsed.kind else {
        return false;
    };
    if !parsed.body.trim().is_empty() {
        return false;
    }
    let has_relationships = !parsed.dependencies.is_empty()
        || !parsed.blocked_tasks.is_empty()
        || !parsed.relations.is_empty();
    parsed
        .sub_bullets
        .iter()
        .any(|bullet| bullet.depth.is_first())
        || (parsed.sub_bullets.is_empty()
            && has_relationships
            && (parsed.has_clip_site() || request.forced_clip.is_some()))
}

/// Whether this parsed item is the clipboard-notes form: a note-less
/// `@route+id` (or `@route+id#drawer`) whose only extra is a clip
/// directive. Forced destinations keep their old behavior, and `--task-ref`
/// selections still require text.
fn is_clip_note_capture(
    parsed: &ParsedCaptureText,
    request: &CaptureRequest,
) -> bool {
    if request.forced_sub_bullet_target.is_some()
        || request.forced_route.is_some()
        || request.forced_section.is_some()
        || request.forced_drawer.is_some()
    {
        return false;
    }
    let CaptureKind::SubBullet { target, .. } = &parsed.kind else {
        return false;
    };
    if !matches!(target, SubBulletTarget::BlockId(_)) {
        return false;
    }
    if !parsed.body.trim().is_empty() {
        return false;
    }
    if !parsed.sub_bullets.is_empty() {
        return false;
    }
    if parsed.clip.is_none() {
        return false;
    }
    if !parsed.dependencies.is_empty()
        || !parsed.blocked_tasks.is_empty()
        || !parsed.relations.is_empty()
    {
        return false;
    }
    true
}

/// Item-wide single-note markers never spread over every note: refuse a
/// schedule or a priority, in that order, with copy personalized by the
/// user's route (the shared resolver owns it). `%c` is line-owned and
/// `--clip` is a header `%c`, so neither refuses here. The item planner
/// runs this before clipboard I/O.
pub(super) fn refuse_multi_note_markers(
    parsed: &ParsedCaptureText,
    _request: &CaptureRequest,
) -> Result<(), CaptureError> {
    if let Some(message) =
        crate::native::capture_language::multi_note_marker_message(
            parsed.route.as_deref(),
            parsed.scheduled_offset,
            parsed.priority_level,
            false,
        )
    {
        return Err(CaptureError::usage_code(message, "multi_note_marker"));
    }
    Ok(())
}

/// The shared clipboard state and parent-line coordinates a multi-note
/// item plans its line-owned sites against.
pub(super) struct MultiNoteClip<'a> {
    pub(super) snapshot: &'a mut ClipSnapshot,
    pub(super) reservations: &'a mut capture_clip::ClipReservations,
    pub(super) parent_line: usize,
    pub(super) parent_start: usize,
    pub(super) parent_end: usize,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_multi_note_sub_bullet_item(
    request: &CaptureRequest,
    parsed: ParsedCaptureText,
    parsed_index: usize,
    now: chrono::NaiveDateTime,
    today: NaiveDate,
    planner: &mut CaptureBatchPlanner,
    task_settings: &note_tasks::NoteTaskSettings,
    warnings: &mut Vec<CaptureWarning>,
    record_context: &mut super::super::capture_record::CaptureRecordContext,
    dependency_ctx: &mut DependencyContext,
    task_theme_context: &mut CaptureTaskThemeContext,
    sub_bullet_retype: Option<(
        String,
        ExistingTypeMarkerApplication,
        Option<String>,
        SubBulletTarget,
    )>,
    clip: MultiNoteClip<'_>,
    preview_marks: &mut PreviewMarks,
) -> Result<PlannedCaptureItem, CaptureError> {
    refuse_multi_note_markers(&parsed, request)?;
    let CaptureKind::SubBullet {
        target: sub_bullet_target,
        section: glued_section,
    } = parsed.kind.clone()
    else {
        return Err(CaptureError::io(
            "multi-note capture invariant failed: not a sub-bullet",
        ));
    };
    let route = parsed.route.clone().ok_or_else(|| {
        CaptureError::io(
            "sub-bullet capture invariant failed: route is missing",
        )
    })?;
    let relative_target = relative_target(Some(&route));
    let target = request.bob_dir.join(&relative_target);
    let effective_target =
        if let Some((_, _, _, effective)) = sub_bullet_retype.as_ref() {
            effective.clone()
        } else {
            sub_bullet_target.clone()
        };
    // One indent unit for nested rendering, matching today's single-note
    // field. Computed once before any notes stage.
    let child_indent = child_indent_unit(planner, &target)
        .unwrap_or_else(|_| "\t".to_string());
    // Every line-owned site plans once against the shared snapshot, with
    // rows relative to the block it lands in; the header's site (or
    // `--clip`) keeps the clipboard-notes form's bytes.
    let mut parsed = parsed;
    stamp_child_site_sources(&mut parsed.sub_bullets);
    let mut clip_sites = plan_clip_sites(
        &multi_note_effective_clip_sites(
            &parsed,
            request.forced_clip.as_ref(),
            glued_section.is_some(),
        ),
        "",
        &child_indent,
        "",
        clip.snapshot,
        clip.reservations,
        &request.bob_dir,
        now,
        request.no_clip,
        request.dry_run,
        warnings,
    )?;
    attach_clip_site_wires(
        &mut clip_sites,
        &parsed,
        clip.parent_line,
        clip.parent_start,
        clip.parent_end,
    );
    let groups = crate::native::capture_language::drawer_bullet_groups(
        &parsed.sub_bullets,
    );
    let mut filed = MultiNoteFiling::default();
    let mut placed = HashSet::new();
    let mut requirement_writes = Vec::new();
    let mut req_rows = render_existing_req_groups(
        &parsed.sub_bullets,
        &clip_sites,
        &child_indent,
        &mut placed,
    )?;
    if !req_rows.is_empty() {
        let mut req_blocks = req_rows
            .iter()
            .map(|rows| block_text(rows))
            .collect::<Vec<_>>();
        let (plan, report) = plan_insert_reqs_capture(
            planner,
            &request.bob_dir,
            &target,
            &route,
            &effective_target,
            glued_section.as_ref(),
            &mut req_blocks,
            now,
            request.dry_run,
        )?;
        filed.record_parent(&plan);
        // The gate rewrites only each block's head line, so the preview
        // rows take the written head and keep every other row.
        for (rows, block) in req_rows.iter_mut().zip(&req_blocks) {
            if let (Some(head), Some(written)) =
                (rows.first_mut(), block.split('\n').next())
            {
                head.text = written.to_string();
            }
        }
        for rows in &req_rows {
            filed.preview_requirement(rows);
        }
        requirement_writes.push(report);
    }
    // Plan notes in draft order against staged content, so one refusal
    // rolls the whole draft back. Each note block carries its own lines'
    // clip rows; a slot files its clip rows in its own place.
    let mut file_block = |planner: &mut CaptureBatchPlanner,
                          warnings: &mut Vec<CaptureWarning>,
                          filed: &mut MultiNoteFiling,
                          selector: Option<&DrawerSelector>,
                          mut block: MultiNoteBlock|
     -> Result<(), CaptureError> {
        if block.rows.is_empty() {
            // A `--dry-run --no-clip` slot or header writes nothing; the
            // parent and drawer still validate read-only.
            validate_sub_bullet_parent(
                planner,
                &request.bob_dir,
                &target,
                &route,
                &effective_target,
            )?;
            return Ok(());
        }
        block.rows = stamp_capture_note_block(
            planner,
            &target,
            &effective_target,
            &block.rows,
            block.clip_only,
            now,
            task_settings,
            record_context,
            warnings,
        )?;
        let capture_block = block_text(&block.rows);
        let plan = plan_sub_bullet_capture(
            planner,
            &request.bob_dir,
            &target,
            task_settings,
            &route,
            &effective_target,
            selector,
            &capture_block,
            warnings,
        )?;
        filed.file(&plan, block, &capture_block);
        Ok(())
    };
    for (start, end) in groups {
        let header = &parsed.sub_bullets[start];
        let group = &parsed.sub_bullets[start..end];
        if header.req.is_some() {
            continue;
        }
        match (glued_section.as_ref(), header.drawer.clone()) {
            // Drawer bullets file each nested bullet as its own note, then
            // the drawer title's own clip rows as entries of that drawer.
            (None, Some(selector)) => {
                let nested = &group[1..];
                if nested.is_empty() && header.clip.is_none() {
                    return Err(CaptureError::usage_code(
                        crate::native::capture_language::empty_drawer_bullet_error(),
                        "empty_drawer_bullet",
                    ));
                }
                for (note_start, note_end) in
                    capture_language::authored_level_groups(
                        nested,
                        capture_language::AuthoredDepth::NESTED,
                    )
                {
                    if let Some(block) = multi_note_block(
                        &nested[note_start..note_end],
                        &clip_sites,
                        &child_indent,
                        &mut placed,
                    )? {
                        file_block(
                            planner,
                            warnings,
                            &mut filed,
                            Some(&selector),
                            block,
                        )?;
                    }
                }
                if header.clip.is_some() {
                    let ordinal = header
                        .source
                        .as_ref()
                        .map(|source| source.ordinal)
                        .unwrap_or(start + 1);
                    file_block(
                        planner,
                        warnings,
                        &mut filed,
                        Some(&selector),
                        MultiNoteBlock::clip_only(child_site_lines(
                            &clip_sites,
                            ordinal,
                            &mut placed,
                        )?),
                    )?;
                }
            }
            // A glued drawer files every first-level bullet inside it;
            // plain notes file under the task.
            (glued, _) => {
                if let Some(block) = multi_note_block(
                    group,
                    &clip_sites,
                    &child_indent,
                    &mut placed,
                )? {
                    file_block(planner, warnings, &mut filed, glued, block)?;
                }
            }
        }
    }
    // Placed or refused, never dropped: every child site landed in
    // exactly one block above.
    for planned in &clip_sites {
        if let ClipSiteOwner::Child { ordinal } = planned.site.owner
            && !placed.contains(&ordinal)
        {
            return Err(CaptureError::io(format!(
                "clip placement invariant failed: the `%c` on child {ordinal} has no anchor in this block"
            )));
        }
    }
    // The header's `%c` (or `--clip`) files clip notes under the task, or
    // the glued drawer, after every authored note.
    if clip_sites
        .iter()
        .any(|planned| planned.site.owner == ClipSiteOwner::Parent)
    {
        file_block(
            planner,
            warnings,
            &mut filed,
            glued_section.as_ref(),
            MultiNoteBlock::clip_only(parent_site_lines(&clip_sites).to_vec()),
        )?;
    }
    let MultiNoteFiling {
        mut notes,
        requirement_previews,
        drawers,
        mut first_parent_line,
        mut first_parent_text,
        mut first_parent_status_symbol,
        mut first_parent_status_name,
        first_block_id,
        first_placement,
        ..
    } = filed;
    let first_block_id = first_block_id.or_else(|| match &effective_target {
        SubBulletTarget::BlockId(block_id) => Some(block_id.clone()),
        SubBulletTarget::Ref { .. } => None,
    });
    if notes.is_empty()
        && requirement_writes.is_empty()
        && clip_sites.is_empty()
    {
        return Err(CaptureError::io(
            "multi-note capture invariant failed: no notes planned",
        ));
    }
    let (clip_output, clips) = clip_site_outputs(&clip_sites);
    // Item drawer: the single drawer that received every note, else null.
    let all_have_drawer = notes.iter().all(|note| note.drawer.is_some());
    let item_drawer = if drawers.len() == 1 && all_have_drawer {
        Some(drawers[0].clone())
    } else {
        None
    };
    notes.splice(0..0, requirement_previews);
    let created = date_string(today);
    let kind_label = capture_kind_label(&parsed.kind);
    // Retype reporting, mirroring the single-note path.
    let mut sub_bullet_task_theme = None;
    let mut sub_bullet_previous = None;
    let mut sub_bullet_type_relocation = None;
    if let Some((original, applied, block_id_opt, _)) = sub_bullet_retype {
        sub_bullet_task_theme = Some(applied.summary.clone());
        sub_bullet_previous = Some(original);
        if let Some(block_id_owned) = block_id_opt {
            let mut empty_refs = Vec::new();
            if let Some(relocation) = task_theme_context.relocate_for_retype(
                planner,
                &applied.task_path,
                &block_id_owned,
                &applied.type_key,
                &applied.type_name,
                now,
                &mut empty_refs,
                warnings,
            )? {
                sub_bullet_type_relocation = Some(relocation.json);
            }
        }
    }
    // Dependency and relation effects report once for the whole item,
    // with the target as owner.
    let mut dependency_summaries: Vec<DependencyUpdateJson> = Vec::new();
    let mut blocks_line_updates: Vec<BlocksLineUpdateJson> = Vec::new();
    let mut absorbed_plain_links: Vec<AbsorbedPlainLinkJson> = Vec::new();
    let mut dependency_linked_from_updates: Vec<BlocksLineUpdateJson> =
        Vec::new();
    let minted_dependent_block_id: Option<MintedDependentBlockIdJson> = None;
    let mut dependency_block_refs: Vec<TaskBlockRef> = Vec::new();
    let mut pomodoro_refs: Vec<PomodoroBlockRef> = Vec::new();
    // Existing-task `&` writes.
    if let Some(target_dep) = parsed.dependency_target.clone()
        && target_dep.kind == ParsedDependencyTargetKind::ExistingTask
        && matches!(parsed.kind, CaptureKind::SubBullet { .. })
    {
        let (route_dep, block_id_dep) = match target_dep {
            ParsedDependencyTarget {
                route: Some(route_dep),
                block_id: Some(block_id_dep),
                ..
            } => (route_dep, block_id_dep),
            _ => {
                return Err(CaptureError::io(
                        "dependency invariant failed: existing-task target without route and block ID",
                    ));
            }
        };
        if !parsed.dependencies.is_empty() {
            let update = plan_existing_task_dependencies(
                dependency_ctx,
                planner,
                &request.bob_dir,
                now,
                &DependentRef::from_route(&route_dep, &block_id_dep),
                &parsed.dependencies,
                warnings,
                ExistingDependencyOptions::ampersand(),
            )?;
            // Absorb like the single-note path.
            let mut tmp_summaries = Vec::new();
            let mut tmp_blocks = Vec::new();
            let mut tmp_refs = Vec::new();
            let mut tmp_pomo: Vec<PomodoroBlockRef> = Vec::new();
            let mut tmp_absorbed = Vec::new();
            let mut tmp_linked_from = Vec::new();
            absorb_dependency_write(
                update,
                &mut tmp_summaries,
                &mut tmp_refs,
                &mut tmp_pomo,
                &mut tmp_blocks,
                &mut tmp_absorbed,
                &mut tmp_linked_from,
            );
            dependency_summaries.extend(tmp_summaries);
            blocks_line_updates.extend(tmp_blocks);
            absorbed_plain_links.extend(tmp_absorbed);
            dependency_linked_from_updates.extend(tmp_linked_from);
            dependency_block_refs.extend(tmp_refs);
            pomodoro_refs.extend(tmp_pomo);
        }
    }
    if !parsed.blocked_tasks.is_empty() {
        let owner = star_owner_ref(
            &parsed,
            &relative_target,
            first_block_id.as_deref(),
            minted_dependent_block_id.as_ref(),
            None,
        )?;
        let options = match &parsed.dependency_target {
            Some(target)
                if target.kind == ParsedDependencyTargetKind::ExistingTask =>
            {
                ExistingDependencyOptions::star_existing_owner()
            }
            _ => ExistingDependencyOptions::star_new_blocker(),
        };
        let writes = plan_blocked_task_writes(
            dependency_ctx,
            planner,
            &request.bob_dir,
            now,
            &owner,
            &parsed.blocked_tasks,
            warnings,
            options,
        )?;
        for write in writes {
            let mut tmp_summaries = Vec::new();
            let mut tmp_blocks = Vec::new();
            let mut tmp_refs = Vec::new();
            let mut tmp_pomo: Vec<PomodoroBlockRef> = Vec::new();
            let mut tmp_absorbed = Vec::new();
            let mut tmp_linked_from = Vec::new();
            absorb_dependency_write(
                write,
                &mut tmp_summaries,
                &mut tmp_refs,
                &mut tmp_pomo,
                &mut tmp_blocks,
                &mut tmp_absorbed,
                &mut tmp_linked_from,
            );
            dependency_summaries.extend(tmp_summaries);
            blocks_line_updates.extend(tmp_blocks);
            absorbed_plain_links.extend(tmp_absorbed);
            dependency_linked_from_updates.extend(tmp_linked_from);
            dependency_block_refs.extend(tmp_refs);
            pomodoro_refs.extend(tmp_pomo);
        }
    }
    let mut relation_updates: Vec<RelationUpdateJson> = Vec::new();
    let mut relation_cancels: Vec<RelationCancelJson> = Vec::new();
    let mut relation_completes: Vec<RelationCompleteJson> = Vec::new();
    let mut relation_merge_output = RelationMergeOutput::default();
    let mut close_day_file: Option<String> = None;
    let mut close_task_block_refs: Vec<TaskBlockRef> = Vec::new();
    let mut close_req_owners: Vec<
        crate::native::task_complete::req_close::ReqCloseOwner,
    > = Vec::new();
    let mut linked_from_line_updates = dependency_linked_from_updates;
    let mut minted_relation_block_ids: Vec<MintedRelationBlockIdJson> =
        Vec::new();
    let mut mirror_skipped: Vec<MirrorSkippedJson> = Vec::new();
    if !parsed.relations.is_empty() {
        let owner = locate_relation_owner(
            dependency_ctx,
            planner,
            &request.bob_dir,
            &parsed,
            &relative_target,
            first_block_id.as_deref(),
            None,
            None,
            &String::new(),
        )?;
        let owner_kind = match &parsed.dependency_target {
            Some(target)
                if target.kind == ParsedDependencyTargetKind::ExistingTask =>
            {
                RelationOwnerKind::Existing
            }
            _ => RelationOwnerKind::New,
        };
        // The same write-then-close sequence the single-note path runs, so
        // a configured complete or cancel label acts on the owner (`~`) or
        // the picked source (`~~`) exactly as it does beside one note.
        let staged = plan_item_relations(
            dependency_ctx,
            planner,
            request,
            (&parsed).into(),
            &owner,
            owner_kind,
            now,
            warnings,
            preview_marks,
        )?;
        let reports = staged.writes;
        let close = staged.close;
        relation_updates = reports.updates;
        linked_from_line_updates.extend(reports.linked_from);
        minted_relation_block_ids.extend(reports.minted);
        mirror_skipped = reports.skipped;
        dependency_block_refs.extend(reports.source_refs);
        relation_cancels = close.cancels;
        relation_completes = close.completes;
        relation_merge_output = RelationMergeOutput {
            merges: close.merges,
            offer_rows: close.merge_offer_rows,
            merge_line_origins: close.merge_line_origins,
            ..Default::default()
        };
        pomodoro_refs.extend(close.pomodoro_refs);
        close_task_block_refs = close.task_block_refs;
        close_req_owners = close.req_owners;
        close_day_file = close.day_file;
    }
    let (dependency_update, dependency_updates) =
        fold_dependency_updates(dependency_summaries);
    dependency_block_refs = relocate_task_block_refs(
        dependency_ctx,
        planner,
        &request.bob_dir,
        dependency_block_refs,
    )?;
    // Every staged effect (`&`, `*`, relation mirrors, cancel and complete
    // commits) can move or re-status the parent after its notes landed, so
    // the reported parent is re-read from the final staged text by its
    // block id rather than carried from the first note's plan.
    if let Some(block_id) = first_block_id.as_deref() {
        let contents = current_note_text(planner, &target)?;
        let scan = note_tasks::scan(&contents, dependency_ctx.settings());
        if let Ok(task) = lookup_staged_task(
            &scan,
            &display_relative(&relative_target),
            block_id,
        ) {
            first_parent_line = Some(task.line_index + 1);
            first_parent_text = Some(task.description.clone());
            first_parent_status_symbol = Some(task.status_symbol);
            first_parent_status_name = Some(task.status_name.clone());
        }
    }
    let parent_line = first_parent_line;
    let parent_text = first_parent_text;
    let task_block_refs = if let (Some(line), Some(block_id)) =
        (parent_line, first_block_id.clone())
    {
        // Parent line is 1-based in details; refs want 0-based.
        vec![TaskBlockRef {
            target: target.clone(),
            relative_target: relative_target.to_string_lossy().into_owned(),
            route: route.clone(),
            line: line.saturating_sub(1),
            block_id: Some(block_id),
            role: TaskBlockRole::SubBullet,
        }]
    } else if let Some(line) = parent_line {
        vec![TaskBlockRef {
            target: target.clone(),
            relative_target: relative_target.to_string_lossy().into_owned(),
            route: route.clone(),
            line: line.saturating_sub(1),
            block_id: None,
            role: TaskBlockRole::SubBullet,
        }]
    } else {
        Vec::new()
    };
    let _ = parsed_index;
    Ok(PlannedCaptureItem {
        result: CaptureItemResult {
            existing_sase_block: None,
            task_edit: None,
            machine: None,
            inferred_route: None,
            snooze: None,
            note_pull: None,
            record_note: None,
            notebook: None,
            requirements: requirement_writes,
            ok: true,
            dry_run: request.dry_run,
            routed: parsed.route.is_some(),
            route_label: parsed
                .route
                .as_deref()
                .map(route_label)
                .unwrap_or_default(),
            route: parsed.route.clone(),
            relative_target: relative_target.to_string_lossy().into_owned(),
            target: target.display().to_string(),
            text: String::new(),
            task_line: String::new(),
            task_theme: sub_bullet_task_theme,
            type_relocation: sub_bullet_type_relocation,
            kind: kind_label,
            fanout: None,
            created,
            scheduled: None,
            priority: None,
            priority_label: None,
            fresh: None,
            fresh_lane: None,
            placement: first_placement.unwrap_or(Placement::Appended),
            sub_bullets: Vec::new(),
            notes,
            drawers: drawers.clone(),
            clip: clip_output,
            clips,
            schedule_log: None,
            block_id: first_block_id,
            day_file: close_day_file,
            block_link: None,
            pomodoro_link_placement: None,
            parent_line,
            parent_text,
            drawer: item_drawer,
            task_line_todos: Default::default(),
            marks: Vec::new(),
            preview_rows: Vec::new(),
            parent_status_symbol: first_parent_status_symbol,
            parent_status_name: first_parent_status_name,
            toggle_direction: None,
            previous_task_line: sub_bullet_previous,
            status_symbol: None,
            status_name: None,
            previous_status_symbol: None,
            previous_status_name: None,
            pomodoro_name: None,
            creates_pomodoro: None,
            pomodoro_already_linked: None,
            removed_pomodoro_links: None,
            removed_scheduled: None,
            pomodoro_selector_unused: None,
            toggle_behavior: None,
            status_changed: None,
            pomodoro_link_action: None,
            pomodoro_link_source: None,
            pomodoro_link_destination: None,
            project_note: None,
            pomodoro_start: None,
            pomodoro_adjust: None,
            pomodoro_shift: None,
            pomodoro_split: None,
            pomodoro_merge: None,
            pomodoro_close: None,
            pomodoro_past: None,
            pomodoro_reset: None,
            dependency_update,
            consumed_links: Vec::new(),
            task_complete: None,
            took: None,
            past_record: None,
            toggle_task_description: None,
            r#ref: None,
            gmail: Vec::new(),
            link_guard: None,
            dropped_dependencies: Vec::new(),
            blocks_line_updates,
            minted_dependent_block_id,
            dependency_updates,
            minted_blocker_block_id: None,
            relation_updates,
            relation_cancels,
            relation_completes,
            relation_merge_output,
            transfer_move_output: super::transfer::TransferMoveOutput {
                absorbed_plain_link_output: AbsorbedPlainLinkOutput {
                    absorbed_plain_links,
                },
                ..Default::default()
            },
            linked_from_line_updates,
            minted_relation_block_ids,
            mirror_skipped,
            list: None,
            relation_label_hides: Vec::new(),
            relation_successors: Vec::new(),
            relation_held: Vec::new(),
            relation_check: None,
            relation_groups: Vec::new(),
        },
        clip_plans: into_clip_plans(clip_sites),
        pomodoro_refs,
        task_block_refs: {
            let mut refs = task_block_refs;
            refs.extend(dependency_block_refs);
            refs.extend(close_task_block_refs);
            refs
        },
        project_move_landings: Vec::new(),
        req_owners: close_req_owners,
        req_closing: None,
    })
}
