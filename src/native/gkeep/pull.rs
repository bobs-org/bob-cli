//! `bob gkeep pull`: guarded drain transaction.
//!
//! A Keep note is archived only when its current content fingerprint
//! matches a task block in the vault that was atomically written,
//! fsynced, re-read and parse-verified, and committed when the vault is
//! a Git worktree. A duplicate is always preferred over data loss.
//!
//! Pictures follow the same rule (see `images`): they are saved before the
//! note that links them, verified and committed with it, and a note whose
//! picture could still be fetched later is held back instead of archived.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File, OpenOptions},
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use fs2::FileExt;
use serde_json::json;

use super::{
    adapter::{AdapterClient, Credentials},
    batch::{self, Batch, BatchWriter, RecoveryScope, WriteItem},
    config::GkeepConfig,
    images::Pictures,
    imports,
    ledger::{Journal, JournalEvent, JournalRecord, Ledger},
    model::{note_ref, ArchiveStatus, ArchiveTarget, KeepNote},
    plan::{NoteState, Plan, PlanAction, PlanOptions, PlannedNote},
    render::{
        display_title, render_note, render_note_with_fallback,
        render_repeat_video_note,
    },
    route::{NoteRoute, Routes},
    status_cache::StatusCache,
    ui,
};
use super::{GkeepError, PullArgs};
use crate::native::highlights_ref::ingest::{
    ingest_url_with_youtube_oembed, youtube_metadata_ingest_error,
    CreatedIntake, IngestOutcome, IngestRequest,
};
use crate::native::url_routing::{
    library_verdicts, LibraryVerdict, RefIntent, RouteHint, UrlRoutingPolicy,
};
use crate::native::{
    capture, env as bob_env, note_tasks, ob,
    style::{self, Styler},
};

/// One URL-only note's clip outcome from the pre-pass, plus the
/// canonical parent route selected for it before any clipping.
#[derive(Debug, Clone)]
struct ClipReport {
    id: String,
    intent: RefIntent,
    parent: String,
    outcome: ClipOutcome,
}

/// The pre-pass result for one URL-only note.
#[derive(Debug, Clone)]
enum ClipOutcome {
    Created {
        pdf: String,
        note: Option<String>,
        intake: CreatedIntake,
        route: String,
    },
    AlreadyInLibrary {
        note: String,
    },
    AlreadyQueued {
        pdf: String,
    },
    FailedRetryable {
        kind: String,
        message: String,
    },
    FailedPermanent {
        kind: String,
        message: String,
        fallback: String,
    },
    TitleMismatch,
    RepeatTimestamp {
        note: String,
        url: String,
        seconds: u32,
    },
    WouldClip {
        verdict: LibraryVerdict,
    },
}

impl ClipOutcome {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Created { .. } => "created",
            Self::AlreadyInLibrary { .. } => "already_in_library",
            Self::AlreadyQueued { .. } => "already_queued",
            Self::FailedRetryable { .. } => "failed_retryable",
            Self::FailedPermanent { .. } => "failed_permanent",
            Self::TitleMismatch => "title_mismatch",
            Self::RepeatTimestamp { .. } => "repeat_timestamp",
            Self::WouldClip { .. } => "would_clip",
        }
    }
}

/// The clip pre-pass: per-note reports plus the successful clips due
/// for archive.
#[derive(Debug, Clone, Default)]
struct ClipSet {
    reports: Vec<ClipReport>,
    archives: Vec<ArchiveTarget>,
}

impl ClipSet {
    fn for_id(&self, id: &str) -> Option<&ClipReport> {
        self.reports.iter().find(|report| report.id == id)
    }

    /// Successful clips (an intake PDF or library note exists).
    fn clipped(&self) -> usize {
        self.reports
            .iter()
            .filter(|report| {
                matches!(report.outcome, ClipOutcome::Created { .. })
            })
            .count()
    }

    /// Retryable failures: the note stays in Keep and the run fails.
    fn failed_retryable(&self) -> usize {
        self.reports
            .iter()
            .filter(|report| {
                matches!(report.outcome, ClipOutcome::FailedRetryable { .. })
            })
            .count()
    }

    fn count(&self, outcome: &str) -> usize {
        self.reports
            .iter()
            .filter(|report| report.outcome.as_str() == outcome)
            .count()
    }
}

/// Load the URL routing policy for `pull`. `-R` disables routing;
/// a config error warns and disables it too (a bare URL then simply
/// stays a task). A `gkeep: false` toggle disables it silently.
fn load_gkeep_routing(no_ref: bool) -> Option<UrlRoutingPolicy> {
    match super::plan::load_gkeep_routing(no_ref) {
        Ok(routing) => routing,
        Err(error) => {
            eprintln!("bob gkeep pull: warning: URL routing is off: {error}");
            None
        }
    }
}

pub(super) fn pull_lock_path() -> PathBuf {
    bob_env::bob_cli_state_dir().join("gkeep").join("pull.lock")
}

fn journal_path() -> PathBuf {
    bob_env::bob_cli_state_dir()
        .join("gkeep")
        .join("journal.jsonl")
}

fn current_ts() -> String {
    ui::now_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Outcome of asking the adapter to archive each note, by Keep id.
type ArchiveStatuses = BTreeMap<String, (ArchiveStatus, Option<String>)>;

/// What a run is about to report. A dry run fills `written` with the tasks
/// it would write.
struct Outcome {
    /// The vault-relative note that untagged tasks go to.
    target: String,
    plan: Plan,
    routes: Routes,
    clips: ClipSet,
    pictures: Pictures,
    written: Vec<WriteItem>,
    failures: Failures,
    commit: Option<String>,
}

impl Outcome {
    fn is_written(&self, id: &str) -> bool {
        self.written.iter().any(|item| item.note.id == id)
    }

    /// The vault-relative note `planned`'s task goes to: the one its tags
    /// name, else the configured target.
    fn destination(&self, planned: &PlannedNote) -> String {
        self.routes
            .of(&planned.note.id)
            .destination()
            .unwrap_or_else(|| self.target.clone())
    }

    /// Whether `planned` is filed as a task: a write, a permanent
    /// clip-failure fallback, a titled-video mismatch, or a repeat
    /// timestamp.
    fn is_task(&self, planned: &PlannedNote) -> bool {
        matches!(
            planned.action,
            PlanAction::Write | PlanAction::WriteRevision
        ) || clip_fallback(planned, &self.clips).is_some()
    }

    /// Whether this run writes that task: its pictures don't hold it back.
    fn writes_task(&self, planned: &PlannedNote) -> bool {
        self.is_task(planned) && self.pictures.hold(planned).is_none()
    }

    /// Notes the run failed on: a task not written, an archive refused, or
    /// a clip to retry. Those stay in Keep.
    fn failed(&self, statuses: &ArchiveStatuses) -> usize {
        let unwritten = self.plan.notes.iter().filter(|planned| {
            self.is_task(planned) && !self.is_written(&planned.note.id)
        });
        let refused =
            statuses.values().filter(|(status, _)| !status.is_success());
        unwritten.count() + refused.count() + self.clips.failed_retryable()
    }

    /// The notes this run writes, for the report's headline.
    fn destinations(&self) -> String {
        let named: BTreeSet<String> = self
            .plan
            .notes
            .iter()
            .filter(|planned| self.writes_task(planned))
            .map(|planned| self.destination(planned))
            .collect();
        match named.len() {
            0 => self.target.clone(),
            1..=3 => named.into_iter().collect::<Vec<_>>().join(", "),
            count => format!("{count} notes"),
        }
    }

    /// The note's title in a report row, without tags that were followed.
    fn title(&self, planned: &PlannedNote) -> String {
        let route = self.routes.of(&planned.note.id);
        truncate_title(&display_title(&route.task_note(&planned.note)))
    }

    /// The ` → dev.md · 1 image · …` part of a written note's row.
    fn written_suffix(&self, planned: &PlannedNote) -> String {
        format!(
            " → {}{}{}",
            self.destination(planned),
            self.pictures.row_suffix(&planned.note),
            self.remark(planned)
        )
    }

    /// The ` · …` remark on tags that were not followed to the letter.
    fn remark(&self, planned: &PlannedNote) -> String {
        self.routes
            .of(&planned.note.id)
            .remark()
            .map_or_else(String::new, |remark| format!(" · {remark}"))
    }

    /// Why a planned task is not in the vault.
    fn not_written(&self, id: &str) -> String {
        match self.failures.of(id) {
            Some((dest, error)) => format!(
                "NOT written to {dest} ({}) · left in Keep for the next pull",
                error.kind()
            ),
            None => "NOT written: verification failed".to_string(),
        }
    }

    fn markdown(&self) -> Option<String> {
        (!self.written.is_empty())
            .then(|| batch::joined_markdown(&self.written))
    }
}

/// Destinations this run could not write, and the Keep notes left behind
/// because of them. The other destinations went ahead.
#[derive(Debug, Default)]
struct Failures {
    destinations: Vec<(String, GkeepError)>,
    /// Keep id to its entry in `destinations`.
    notes: BTreeMap<String, usize>,
}

impl Failures {
    fn add(
        &mut self,
        dest: String,
        notes: impl IntoIterator<Item = String>,
        error: GkeepError,
    ) {
        let index = self.destinations.len();
        self.destinations.push((dest, error));
        self.notes.extend(notes.into_iter().map(|id| (id, index)));
    }

    /// Whether an earlier failure keeps this note from being written to
    /// `dest`. If so, the note is recorded as left behind.
    fn holds(&mut self, id: &str, dest: &str) -> bool {
        if self.notes.contains_key(id) {
            return true;
        }
        let failed = self
            .destinations
            .iter()
            .position(|(failed, _)| failed == dest);
        if let Some(index) = failed {
            self.notes.insert(id.to_string(), index);
        }
        failed.is_some()
    }

    fn of(&self, id: &str) -> Option<&(String, GkeepError)> {
        Some(&self.destinations[*self.notes.get(id)?])
    }

    fn errors(&self) -> impl Iterator<Item = &GkeepError> {
        self.destinations.iter().map(|(_, error)| error)
    }
}

pub(crate) fn run(args: &PullArgs) -> i32 {
    pull(args).unwrap_or_else(|error| {
        ui::report_error("pull", &error, args.error_format())
    })
}

/// One whole pull. An error means the run stopped before it had anything to
/// report; a problem with one note or one destination is in the report.
fn pull(args: &PullArgs) -> Result<i32, GkeepError> {
    let is_json = args.format.is_json();
    let show_progress = !is_json && !args.quiet;

    // Guard: per-host pull lock, skipped for dry runs. Contention
    // reports "already running"; other I/O errors report the real error.
    let _pull_guard = if args.dry_run {
        None
    } else {
        Some(acquire_pull_lock()?)
    };

    // Resolve config, token, adapter, then snapshot Keep.
    let config = GkeepConfig::resolve(None)?;
    let (token, _) = config.read_token()?;
    let client = AdapterClient::resolve(&config)?;
    let creds = Credentials::from_config(&config, &token);
    let started_at = ui::now_utc();
    let notes = client
        .snapshot(
            &creds,
            false,
            show_progress.then_some("Syncing Google Keep"),
        )
        .inspect_err(|error| {
            StatusCache::record_failure(&config, error, started_at);
        })?;
    let bob_dir = args.bob_dir();
    if let Some(observation) = super::status_cache::observe_default(
        &notes, &bob_dir, started_at, "pull",
    ) {
        StatusCache::record_observation(&config, observation);
    }

    // Strict --id resolution before planning.
    if !args.id.is_empty() {
        super::plan::resolve_ids(&notes, &args.id)?;
    }

    // Scan the ledger, vault import store, and journal before the vault
    // lock: the clip pre-pass below runs under the pull lock but outside
    // the vault lock, so long clips never block vault maintenance.
    // Malformed store files fail before any task write or archive call.
    let ledger = scan_ledger(&bob_dir)?;
    let store = read_store(&bob_dir)?;
    let journal = read_journal()?;
    if journal.skipped > 0 {
        ui::warn(&format!(
            "skipped {} corrupt journal lines",
            journal.skipped
        ));
    }
    for group in &ledger.duplicates() {
        eprintln!(
            "warning duplicate gkeep marker {}:{} at {}",
            group.id,
            group.fp,
            group.locations.join(", ")
        );
    }
    // A migration's own batch waits for `migrate-tasks`.
    let unfinished = imports::unfinished(&store)
        .iter()
        .any(|(_, file)| !file.is_migration());
    if unfinished {
        ui::warn(if args.dry_run {
            "unresolved gkeep import transaction(s) present; a real pull recovers them under the vault lock (dry-run changes nothing)"
        } else {
            "unfinished gkeep import transaction(s) present; recovery runs under the vault lock"
        });
    }

    let plan_opts = PlanOptions {
        include_pinned: args.include_pinned,
        include_shared: args.include_shared,
        ids: args.id.clone(),
        limit: args.limit.map(|value| value as usize),
        routing: load_gkeep_routing(args.no_ref),
    };
    let plan = super::plan::classify_with_imports(
        &notes, &ledger, &journal, &store, &plan_opts,
    );
    let routes = Routes::read(&bob_dir, &notes);

    // Select and remember Keep parents before clipping: `#+name`, note
    // `@route`, explicit `-P`, an interactive answer, then `gkeep_inbox`.
    // An invalid CLI parent fails before any clip or mutation.
    let parents = select_keep_parents(
        &plan,
        &routes,
        &bob_dir,
        args.parent.as_deref(),
        args.quiet,
        is_json,
    )?;

    // Clip URL-only notes before the target check and the vault lock,
    // under the pull lock. A dry run only computes offline verdicts.
    if !args.dry_run {
        StatusCache::invalidate(&config, ui::now_utc());
    }
    let clips = run_clip_pre_pass(
        &plan,
        &bob_dir,
        &parents,
        args.dry_run,
        args.quiet,
        is_json,
    );

    // Fetch every picture the planned writes need, also outside the vault
    // lock. A dry run fetches too: previewing the exact embeds needs the
    // bytes, and it makes `-d` a safe check that downloads work.
    let pictures = if args.no_images {
        Pictures::off()
    } else {
        Pictures::download(&client, &creds, &plan, show_progress)
    };
    let mut outcome = Outcome {
        target: config.target().replace('\\', "/"),
        plan,
        routes,
        clips,
        pictures,
        written: Vec::new(),
        failures: Failures::default(),
        commit: None,
    };

    // Dry runs stop at the plan: no locks, no clips, no writes, no
    // archive calls, no receipt writes, no marker cleanup.
    if args.dry_run {
        outcome.pictures.preview(&bob_dir, &outcome.plan);
        for (dest, planned) in group_writes(&mut outcome) {
            let indent = note_indent(&bob_dir.join(&dest));
            let items = render_writes(&outcome, &dest, &planned, indent);
            outcome.written.extend(items);
        }
        batch::refuse_agent_requests(
            "",
            &batch::joined_markdown(&outcome.written),
        )?;
        return Ok(print_dry_run(args, &outcome));
    }

    // The target note is needed only when something is going there. When
    // other notes get tasks too, its batch fails alone.
    let writing: BTreeSet<String> = outcome
        .plan
        .notes
        .iter()
        .filter(|planned| outcome.writes_task(planned))
        .map(|planned| outcome.destination(planned))
        .collect();
    if writing.iter().eq([&outcome.target])
        && !bob_dir.join(&outcome.target).is_file()
    {
        return Err(batch::missing_note(&outcome.target));
    }

    let run = Run {
        args,
        config: &config,
        client: &client,
        creds: &creds,
        bob_dir: &bob_dir,
        notes: &notes,
    };
    // Nothing to write (only pending/skipped, or clips alone): skip
    // write, verify, and commit, take no vault lock, and go straight
    // to the guarded archive — unless an unfinished transaction or a
    // verified-but-uncommitted receipt needs vault-lock recovery first.
    // A verified receipt is not proof of a Git commit.
    let child_env = ob::child_env();
    let git = (!args.no_commit && is_git_worktree(&bob_dir, &child_env)?)
        .then_some(&child_env);
    let receipt_backed_archive = outcome.plan.notes.iter().any(|planned| {
        matches!(planned.action, PlanAction::ArchiveOnly)
            && imports::has_verified(
                &store,
                &planned.note.id,
                &planned.note.content.fingerprint(),
            )
    });
    if writing.is_empty()
        && !unfinished
        && !(git.is_some() && receipt_backed_archive)
    {
        return Ok(finish_with_archive(&run, &outcome));
    }

    // Take `bob_sync.lock` before re-reading import evidence and the
    // destinations. (Obsidian ignores the lock, so CAS still guards the
    // writes.)
    let vault_guard = acquire_vault_lock(is_json)?;
    let unverified =
        write_vault(&run, &mut outcome, &plan_opts, &writing, git)?;
    drop(vault_guard);

    let code = finish_with_archive(&run, &outcome);
    if !args.quiet {
        for id in unverified {
            eprintln!("bob gkeep pull: verification failed for {id}");
        }
    }
    Ok(code)
}

/// What one run works with once Keep has answered.
struct Run<'a> {
    args: &'a PullArgs,
    config: &'a GkeepConfig,
    client: &'a AdapterClient,
    creds: &'a Credentials,
    bob_dir: &'a Path,
    /// Every note in the snapshot, planned or not.
    notes: &'a [KeepNote],
}

/// The part of a pull that needs the vault lock: settle what earlier runs
/// left, write one batch per destination, and commit it all at once.
/// Returns the Keep ids whose tasks could not be read back.
///
/// Newly synced vault records cannot bypass planning: history and names are
/// re-read under this lock, and unfinished transactions resolve before any
/// fresh import is classified. Slow clipping and downloads stay outside the
/// lock and are reused, never redone.
fn write_vault(
    run: &Run,
    outcome: &mut Outcome,
    plan_opts: &PlanOptions,
    writing: &BTreeSet<String>,
    git: Option<&ob::ChildEnv>,
) -> Result<Vec<String>, GkeepError> {
    let bob_dir = run.bob_dir;
    let mut recovery = batch::recover(
        bob_dir,
        RecoveryScope::Pull { writing },
        &note_tasks::read_settings(bob_dir),
    )?;
    if let Some(child_env) = git {
        batch::reopen_uncommitted_losses(
            bob_dir,
            child_env,
            &mut recovery.store,
            run.notes,
        )?;
    }
    for stuck in recovery.stuck {
        outcome.failures.add(stuck.dest, stuck.notes, stuck.error);
    }
    outcome.plan = super::plan::classify_with_imports(
        run.notes,
        &scan_ledger(bob_dir)?,
        &read_journal()?,
        &recovery.store,
        plan_opts,
    );
    outcome.routes = Routes::read(bob_dir, run.notes);

    // Pictures go in before the receipts and the notes, so a link never
    // points at a missing file. Dropping this guard removes the ones no
    // note links in the end.
    let mut saved = outcome.pictures.save(bob_dir, &outcome.plan);
    let writer = BatchWriter::new(bob_dir, git);
    let mut batches = Vec::new();
    for (dest, planned) in group_writes(outcome) {
        let written = writer.write(&dest, &mut saved, |indent| {
            render_writes(outcome, &dest, &planned, indent)
        });
        match written {
            Ok(batch) => batches.push(batch),
            Err(error) => {
                let ids = planned.into_iter().map(|planned| planned.note.id);
                outcome.failures.add(dest, ids, error);
            }
        }
    }
    drop(saved);

    // One scoped commit holds every batch plus what an earlier run verified
    // but never committed. Other dirty or staged files remain untouched. A
    // failed commit leaves Keep untouched.
    if let Some(child_env) = git {
        if !batches.is_empty() {
            batch::fail_if_injected(
                "BOB_GKEEP_TEST_FAIL_AFTER_COMMIT",
                &outcome.target,
            )?;
        }
        let count: usize =
            batches.iter().map(|batch| batch.written.len()).sum();
        let message = if count == 0 {
            "bob gkeep pull: recover verified imports".to_string()
        } else {
            format!("bob gkeep pull: {count} notes from Google Keep")
        };
        let settled = outcome
            .plan
            .notes
            .iter()
            .map(|planned| &planned.note)
            .filter(|note| outcome.failures.of(&note.id).is_none());
        outcome.commit = batch::commit_imports(
            bob_dir,
            child_env,
            &message,
            &read_store(bob_dir)?,
            settled,
            batches.iter().flat_map(Batch::paths),
        )
        .inspect_err(|_| {
            // This error is the whole report, so name the others here.
            for error in outcome.failures.errors() {
                eprintln!("bob gkeep pull: {}", error.message());
            }
        })?;
        if outcome.commit.is_some() {
            batches.retain(|batch| {
                let Err(error) = writer.confirm_committed(batch) else {
                    return true;
                };
                let ids = batch.written.iter().map(|item| item.note.id.clone());
                outcome.failures.add(batch.dest.clone(), ids, error);
                false
            });
        }
    }
    let mut unverified = Vec::new();
    for batch in batches {
        outcome.written.extend(batch.written);
        unverified.extend(batch.unverified);
    }
    Ok(unverified)
}

fn scan_ledger(bob_dir: &Path) -> Result<Ledger, GkeepError> {
    Ledger::scan(bob_dir).map_err(|error| {
        GkeepError::runtime("vault", format!("scan the vault ledger: {error}"))
    })
}

fn read_store(bob_dir: &Path) -> Result<imports::Store, GkeepError> {
    imports::read_all(bob_dir).map_err(|error| {
        GkeepError::runtime(
            "vault",
            format!("read the gkeep import store: {error}"),
        )
    })
}

fn read_journal() -> Result<Journal, GkeepError> {
    Journal::read(&journal_path()).map_err(|error| {
        GkeepError::runtime("vault", format!("read the gkeep journal: {error}"))
    })
}

/// Whether the vault is a Git worktree. When `git` cannot be started, only
/// vaults that really are repos fail: without a `.git` ancestor the vault
/// simply is not a worktree.
fn is_git_worktree(
    bob_dir: &Path,
    child_env: &ob::ChildEnv,
) -> Result<bool, GkeepError> {
    match ob::detect_git_worktree(bob_dir, child_env) {
        Ok(inside) => Ok(inside),
        Err(error) if has_git_ancestor(bob_dir) => Err(GkeepError::runtime(
            "commit",
            format!("detect the vault Git worktree: {error}"),
        )),
        Err(_) => Ok(false),
    }
}

fn acquire_vault_lock(
    is_json: bool,
) -> Result<ob::MaintenanceLock, GkeepError> {
    let on_first_wait = || {
        let waiting = "waiting for another vault maintenance run…";
        if is_json {
            eprintln!("{waiting}");
        } else {
            eprintln!("{}", Styler::detect().dim(&format!("  {waiting}")));
        }
    };
    ob::acquire_lock_waiting(Duration::from_secs(60), on_first_wait).map_err(
        |error| {
            GkeepError::runtime(
                "lock",
                format!("acquire vault maintenance lock: {error}"),
            )
        },
    )
}

/// The clip report of a URL-only note that becomes a task after all.
fn clip_fallback<'a>(
    planned: &PlannedNote,
    clips: &'a ClipSet,
) -> Option<&'a ClipOutcome> {
    if !matches!(planned.action, PlanAction::CreateRef) {
        return None;
    }
    let outcome = &clips.for_id(&planned.note.id)?.outcome;
    matches!(
        outcome,
        ClipOutcome::FailedPermanent { .. }
            | ClipOutcome::TitleMismatch
            | ClipOutcome::RepeatTimestamp { .. }
    )
    .then_some(outcome)
}

/// The tasks to write, by destination, oldest first within each. A note an
/// earlier failure holds back is left out and recorded.
fn group_writes(outcome: &mut Outcome) -> BTreeMap<String, Vec<PlannedNote>> {
    let mut groups: BTreeMap<String, Vec<PlannedNote>> = BTreeMap::new();
    for planned in &outcome.plan.notes {
        if !outcome.writes_task(planned) {
            continue;
        }
        let dest = outcome.destination(planned);
        if !outcome.failures.holds(&planned.note.id, &dest) {
            groups.entry(dest).or_default().push(planned.clone());
        }
    }
    groups
}

fn render_writes(
    outcome: &Outcome,
    dest: &str,
    planned: &[PlannedNote],
    indent: &str,
) -> Vec<WriteItem> {
    planned
        .iter()
        .map(|planned| render_write(outcome, dest, planned, indent))
        .collect()
}

/// Render one planned task. Permanent clip failures render with a ⚠️ child.
fn render_write(
    outcome: &Outcome,
    dest: &str,
    planned: &PlannedNote,
    indent: &str,
) -> WriteItem {
    let route = outcome.routes.of(&planned.note.id);
    let note = route.task_note(&planned.note);
    let revision = matches!(planned.state, NoteState::Revised);
    let block = match clip_fallback(planned, &outcome.clips) {
        Some(ClipOutcome::FailedPermanent { fallback, .. }) => {
            render_note_with_fallback(&note, indent, revision, fallback)
        }
        Some(ClipOutcome::RepeatTimestamp {
            note: ref_note,
            url,
            seconds,
        }) => render_repeat_video_note(
            &note, indent, revision, ref_note, url, *seconds,
        ),
        _ => {
            render_note(&note, indent, revision, &outcome.pictures.views(&note))
        }
    };
    WriteItem {
        note: planned.note.clone(),
        dest: dest.to_string(),
        markdown: block.with_lead_rows(&route.lead_rows(indent)),
        attachments: outcome.pictures.receipt(&planned.note),
    }
}

/// A note's own indent unit, or a tab when it can't be read.
fn note_indent(path: &Path) -> &'static str {
    fs::read(path)
        .ok()
        .and_then(|bytes| {
            let contents = String::from_utf8_lossy(&bytes);
            capture::dominant_indent_unit(&capture::line_spans(&contents))
        })
        .unwrap_or("\t")
}

/// Choose the parent for each new URL: the note's `#+name`, a valid note
/// `@route`, explicit `-P`, an interactive answer, then `gkeep_inbox`. All
/// explicit values use the strict resolver and canonical route. An unusable
/// tag or note route warns with resolver hints and falls through; an invalid
/// CLI parent is an error before clipping. Selection applies only to
/// references.
fn select_keep_parents(
    plan: &Plan,
    routes: &Routes,
    bob_dir: &Path,
    cli_parent: Option<&str>,
    quiet: bool,
    is_json: bool,
) -> Result<HashMap<String, String>, GkeepError> {
    let mut parents = HashMap::new();
    let targets: Vec<&PlannedNote> = plan
        .notes
        .iter()
        .filter(|planned| {
            matches!(planned.action, PlanAction::CreateRef)
                && planned.ref_intent.is_some()
        })
        .collect();
    if targets.is_empty() {
        return Ok(parents);
    }
    // An invalid CLI parent fails before any clipping or mutation.
    let cli_canonical = if let Some(raw) = cli_parent {
        match crate::native::parent_notes::resolve_parent(bob_dir, raw) {
            Ok(resolved) => Some(resolved.route),
            Err(error) => {
                return Err(GkeepError::setup(
                    "invalid_parent",
                    error.message(),
                ));
            }
        }
    } else {
        None
    };
    let prompt_eligible = std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal()
        && !quiet
        && !is_json;
    let mut sticky_default = "gkeep_inbox".to_string();
    let mut eof_sticky = false;
    for planned in targets {
        match routes.of(&planned.note.id) {
            NoteRoute::To(to) => {
                let parent = &to.parent.route;
                if let Some(token) = planned.ref_route.as_deref()
                    && !crate::native::parent_notes::resolve_parent(
                        bob_dir, token,
                    )
                    .is_ok_and(|resolved| resolved.route == *parent)
                {
                    ui::warn(&format!(
                        "ignoring @{token} on {}: #+{} already files it under {parent}",
                        planned.ref_.as_str(),
                        to.tags.project,
                    ));
                }
                parents.insert(planned.note.id.clone(), parent.clone());
                continue;
            }
            NoteRoute::Problem(problem) => ui::warn(&format!(
                "ignoring the tags on {}: {} — {}",
                planned.ref_.as_str(),
                problem.title,
                problem.hint,
            )),
            NoteRoute::Plain { .. } => {}
        }
        // A valid note `@route` wins over `-P` and the prompt.
        if let Some(route_token) = planned.ref_route.as_deref() {
            match crate::native::parent_notes::resolve_parent(
                bob_dir,
                route_token,
            ) {
                Ok(resolved) => {
                    parents.insert(planned.note.id.clone(), resolved.route);
                    continue;
                }
                Err(error) => {
                    ui::warn(&format!(
                        "ignoring @{} on {}: {}",
                        route_token,
                        planned.ref_.as_str(),
                        error.message().replace('\n', " · "),
                    ));
                }
            }
        }
        if let Some(cli) = cli_canonical.clone() {
            parents.insert(planned.note.id.clone(), cli);
            continue;
        }
        if prompt_eligible && !eof_sticky {
            let intent = planned.ref_intent.clone().expect("filtered intent");
            match prompt_keep_parent(bob_dir, &intent.display, &sticky_default)
            {
                PromptAnswer::Parent(canonical) => {
                    sticky_default = canonical.clone();
                    parents.insert(planned.note.id.clone(), canonical);
                    continue;
                }
                PromptAnswer::Eof => {
                    eof_sticky = true;
                    parents.insert(
                        planned.note.id.clone(),
                        sticky_default.clone(),
                    );
                    continue;
                }
            }
        }
        parents.insert(
            planned.note.id.clone(),
            cli_canonical
                .clone()
                .unwrap_or_else(|| sticky_default.clone()),
        );
    }
    // A non-TTY, quiet, or JSON run without higher-precedence parents
    // files everything under the inbox default.
    Ok(parents)
}

enum PromptAnswer {
    Parent(String),
    Eof,
}

/// Ask per new URL that lacks a higher-precedence parent:
/// `File example.com/essay under [gkeep_inbox]: `. Enter accepts the
/// default; each accepted answer becomes the next prompt's default.
/// Invalid answers print hints and re-prompt. EOF uses the default
/// without looping.
fn prompt_keep_parent(
    bob_dir: &Path,
    display: &str,
    default: &str,
) -> PromptAnswer {
    let stdin = std::io::stdin();
    let mut handle = stdin.lock();
    prompt_keep_parent_from(bob_dir, &mut handle, display, default)
}

fn prompt_keep_parent_from(
    bob_dir: &Path,
    reader: &mut dyn std::io::BufRead,
    display: &str,
    default: &str,
) -> PromptAnswer {
    loop {
        eprint!("File {display} under [{default}]: ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => return PromptAnswer::Eof,
            Ok(_) => {}
            Err(_) => return PromptAnswer::Eof,
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return PromptAnswer::Parent(default.to_string());
        }
        match crate::native::parent_notes::resolve_parent(bob_dir, trimmed) {
            Ok(resolved) => return PromptAnswer::Parent(resolved.route),
            Err(error) => {
                eprintln!(
                    "bob gkeep pull: {}",
                    error.message().replace('\n', "\n  hint: ")
                );
            }
        }
    }
}

/// Clip every `CreateRef` note sequentially, before the vault lock. A
/// dry run only computes offline verdicts and clips nothing. Terminal
/// outcomes (`Created`, `AlreadyInLibrary`, `AlreadyQueued`) append
/// one `ref_created` journal batch per clip immediately, so a crash
/// between clip and archive re-pulls as `ArchiveOnly`.
fn run_clip_pre_pass(
    plan: &Plan,
    bob_dir: &Path,
    parents: &HashMap<String, String>,
    dry_run: bool,
    quiet: bool,
    is_json: bool,
) -> ClipSet {
    let targets: Vec<&PlannedNote> = plan
        .notes
        .iter()
        .filter(|planned| {
            matches!(planned.action, PlanAction::CreateRef)
                && planned.ref_intent.is_some()
        })
        .collect();
    if targets.is_empty() {
        return ClipSet::default();
    }
    if dry_run {
        let intents: Vec<&crate::native::url_routing::UrlIntent> = targets
            .iter()
            .filter_map(|planned| {
                planned.ref_intent.as_ref().map(|intent| &intent.intent)
            })
            .collect();
        let verdicts = library_verdicts(bob_dir, &intents);
        let reports = targets
            .iter()
            .zip(verdicts)
            .map(|(planned, verdict)| ClipReport {
                id: planned.note.id.clone(),
                intent: planned.ref_intent.clone().expect("filtered intent"),
                parent: parents
                    .get(&planned.note.id)
                    .cloned()
                    .unwrap_or_else(|| "gkeep_inbox".to_string()),
                outcome: ClipOutcome::WouldClip { verdict },
            })
            .collect();
        return ClipSet {
            reports,
            archives: Vec::new(),
        };
    }
    let silent = quiet || is_json;
    let total = targets.len();
    let mut clips = ClipSet::default();
    for (index, planned) in targets.iter().enumerate() {
        let intent = planned.ref_intent.clone().expect("filtered intent");
        let parent = parents
            .get(&planned.note.id)
            .cloned()
            .unwrap_or_else(|| "gkeep_inbox".to_string());
        let _spinner = if silent {
            None
        } else {
            Some(ui::Spinner::start(&format!(
                "Clipping {} ({}/{})",
                intent.display,
                index + 1,
                total,
            )))
        };
        let report_progress = |message: &str| {
            eprintln!("  {message}");
        };
        let progress: Option<&dyn Fn(&str)> =
            if silent { None } else { Some(&report_progress) };
        // Clone for the error path: `request` borrows `parent`.
        let parent_for_error = parent.clone();
        let mut prefetched_oembed = None;
        if planned.titled_video_candidate {
            let video_id =
                crate::native::highlights_ref::youtube::YouTubeLink::parse(
                    &intent.original,
                )
                .or_else(|| {
                    crate::native::highlights_ref::youtube::YouTubeLink::parse(
                        &intent.cleaned,
                    )
                })
                .and_then(|link| link.video().map(|video| video.id.clone()));
            if let Some(video_id) = video_id {
                let oembed_result = tempfile::tempdir()
                    .map_err(|error| {
                        crate::native::highlights_ref::youtube::metadata::YoutubeError::Fetch {
                            video_id: video_id.clone(),
                            message: format!("create oEmbed scratch: {error}"),
                        }
                    })
                    .and_then(|scratch| {
                        crate::native::highlights_ref::youtube::metadata::oembed_title(
                            &video_id,
                            scratch.path(),
                        )
                    });
                match oembed_result {
                    Ok(floor) => {
                        let link = super::tags::link_note(&planned.note);
                        let note_folded =
                            crate::native::highlights_ref::youtube::fold_title(
                                link.as_ref().map_or("", |note| {
                                    note.content.title.as_str()
                                }),
                            );
                        let oembed_folded =
                            crate::native::highlights_ref::youtube::fold_title(
                                &floor.title,
                            );
                        if note_folded.is_empty()
                            || note_folded != oembed_folded
                        {
                            clips.reports.push(ClipReport {
                                id: planned.note.id.clone(),
                                intent,
                                parent,
                                outcome: ClipOutcome::TitleMismatch,
                            });
                            continue;
                        }
                        prefetched_oembed = Some(floor);
                    }
                    Err(error) => {
                        let mapped = youtube_metadata_ingest_error(error);
                        let outcome = if mapped.retryable() {
                            ClipOutcome::FailedRetryable {
                                kind: mapped.kind.as_str().to_string(),
                                message: first_line(&mapped.message),
                            }
                        } else {
                            let fallback = mapped.fallback_note(
                                &intent.cleaned,
                                &parent_for_error,
                                intent.listen,
                            );
                            ClipOutcome::FailedPermanent {
                                kind: mapped.kind.as_str().to_string(),
                                message: first_line(&mapped.message),
                                fallback,
                            }
                        };
                        clips.reports.push(ClipReport {
                            id: planned.note.id.clone(),
                            intent,
                            parent,
                            outcome,
                        });
                        continue;
                    }
                }
            }
        }
        let request = IngestRequest {
            bob_dir,
            url: &intent.cleaned,
            original: &intent.original,
            parent: parent.as_str(),
            listen: intent.listen
                && !matches!(
                    intent.route_hint,
                    RouteHint::Podcast
                        | RouteHint::Audiobook
                        | RouteHint::Video
                ),
            producer: "bob gkeep pull",
            progress,
        };
        let outcome = match ingest_url_with_youtube_oembed(
            &request,
            prefetched_oembed.as_ref(),
        ) {
            Ok(ingest) => match ingest {
                IngestOutcome::Created {
                    pdf, intake, route, ..
                } => {
                    let note = match &intake {
                        CreatedIntake::Ingested { note, .. } => {
                            Some(note.clone())
                        }
                        CreatedIntake::Queued { .. } => None,
                    };
                    ClipOutcome::Created {
                        pdf,
                        note,
                        intake,
                        route: route.as_str().to_string(),
                    }
                }
                IngestOutcome::AlreadyInLibrary { note } => {
                    if intent.route_hint == RouteHint::Video
                        && let Some(video) =
                            crate::native::highlights_ref::youtube::YouTubeLink::parse(
                                &intent.original,
                            )
                            .and_then(|link| link.video().cloned())
                        && let Some(seconds) = video.shared_at_seconds
                    {
                        ClipOutcome::RepeatTimestamp {
                            note,
                            url: format!(
                                "https://www.youtube.com/watch?v={}&t={seconds}s",
                                video.id
                            ),
                            seconds,
                        }
                    } else {
                        ClipOutcome::AlreadyInLibrary { note }
                    }
                }
                IngestOutcome::AlreadyQueued { pdf } => {
                    ClipOutcome::AlreadyQueued { pdf }
                }
            },
            Err(error) => {
                if error.retryable() {
                    ClipOutcome::FailedRetryable {
                        kind: error.kind.as_str().to_string(),
                        message: first_line(&error.message),
                    }
                } else {
                    let fallback = error.fallback_note(
                        &intent.cleaned,
                        &parent_for_error,
                        intent.listen,
                    );
                    ClipOutcome::FailedPermanent {
                        kind: error.kind.as_str().to_string(),
                        message: first_line(&error.message),
                        fallback,
                    }
                }
            }
        };
        // Terminal outcomes join the archive set and journal now, one
        // batch per clip, recording the selected parent for replay.
        match &outcome {
            ClipOutcome::Created { pdf, .. } => {
                append_ref_created(
                    &planned.note,
                    pdf,
                    Some(intent.cleaned.clone()),
                    Some(parent.clone()),
                );
                clips.archives.push(ArchiveTarget::for_note(&planned.note));
            }
            ClipOutcome::AlreadyInLibrary { note } => {
                append_ref_created(
                    &planned.note,
                    note,
                    Some(intent.cleaned.clone()),
                    Some(parent.clone()),
                );
                clips.archives.push(ArchiveTarget::for_note(&planned.note));
            }
            ClipOutcome::AlreadyQueued { pdf } => {
                append_ref_created(
                    &planned.note,
                    pdf,
                    Some(intent.cleaned.clone()),
                    Some(parent.clone()),
                );
                clips.archives.push(ArchiveTarget::for_note(&planned.note));
            }
            ClipOutcome::FailedRetryable { .. }
            | ClipOutcome::FailedPermanent { .. }
            | ClipOutcome::TitleMismatch
            | ClipOutcome::RepeatTimestamp { .. }
            | ClipOutcome::WouldClip { .. } => {}
        }
        clips.reports.push(ClipReport {
            id: planned.note.id.clone(),
            intent,
            parent,
            outcome,
        });
    }
    clips
}

/// Append one `ref_created` journal batch: `path` is the intake PDF or
/// the existing ref note, `url` the clipped URL, `parent` the canonical
/// route the pull selected for this URL.
fn append_ref_created(
    note: &KeepNote,
    path: &str,
    url: Option<String>,
    parent: Option<String>,
) {
    let record = JournalRecord {
        ts: current_ts(),
        event: JournalEvent::RefCreated,
        id: note.id.clone(),
        ref_: note_ref(&note.id),
        fp: note.content.fingerprint(),
        path: path.to_string(),
        commit: None,
        status: None,
        url,
        parent,
    };
    if let Err(error) = Journal::append(&journal_path(), &[record]) {
        ui::warn(&format!("append the gkeep journal: {error}"));
    }
}

/// First line of a message, for compact clip reports.
fn first_line(message: &str) -> String {
    message.lines().next().unwrap_or_default().to_string()
}

/// Shell-quote a cleaned URL for the explicit retry command.
fn shell_quote_clip_url(url: &str) -> String {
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

/// How long `acquire_pull_lock` retries a contended lock (see
/// `bob gkeep status`'s momentary shared probe).
const PULL_LOCK_RETRY: Duration = Duration::from_secs(2);
const PULL_LOCK_STEP: Duration = Duration::from_millis(100);

fn acquire_pull_lock() -> Result<File, GkeepError> {
    let path = pull_lock_path();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return Err(GkeepError::runtime(
            "lock",
            format!("create pull lock dir {}: {error}", parent.display()),
        ));
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|error| {
            GkeepError::runtime(
                "lock",
                format!("open pull lock {}: {error}", path.display()),
            )
        })?;
    // `bob gkeep status` probes this lock with a momentary shared lock, so
    // a brief WouldBlock is not another pull: retry before giving up.
    let start = Instant::now();
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(file),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if start.elapsed() >= PULL_LOCK_RETRY {
                    return Err(GkeepError::runtime(
                        "lock",
                        "another bob gkeep pull is already running".to_string(),
                    ));
                }
                std::thread::sleep(PULL_LOCK_STEP);
            }
            Err(error) => {
                return Err(GkeepError::runtime(
                    "lock",
                    format!("lock {}: {error}", path.display()),
                ));
            }
        }
    }
}

/// Whether `dir` or any ancestor contains a `.git` entry.
///
/// Used when `git` cannot be started: a vault with no `.git` ancestor is
/// simply not a worktree, while one with an ancestor keeps the commit
/// failure.
fn has_git_ancestor(dir: &Path) -> bool {
    let mut current = Some(dir);
    while let Some(path) = current {
        let dot_git = path.join(".git");
        if dot_git.is_dir() || dot_git.is_file() {
            return true;
        }
        current = path.parent();
    }
    false
}

/// Re-observe remaining Keep notes after a pull whose archive outcomes
/// are all known. An archive `Error` leaves the cache invalidated.
fn record_post_pull(
    config: &GkeepConfig,
    notes: &[KeepNote],
    bob_dir: &Path,
    archive_status: &ArchiveStatuses,
) {
    if archive_status
        .values()
        .any(|(status, _)| *status == ArchiveStatus::Error)
    {
        return;
    }
    let remaining: Vec<KeepNote> = notes
        .iter()
        .filter(|note| {
            !archive_status
                .get(&note.id)
                .is_some_and(|(status, _)| status.is_success())
        })
        .cloned()
        .collect();
    if let Some(observation) = super::status_cache::observe_default(
        &remaining,
        bob_dir,
        ui::now_utc(),
        "pull",
    ) {
        StatusCache::record_observation(config, observation);
    }
}

/// Archive what is safely in the vault, journal it, and report the run.
fn finish_with_archive(run: &Run, outcome: &Outcome) -> i32 {
    let args = run.args;
    let is_json = args.format.is_json();
    // Archive set: every verified write plus every pending note, which the
    // ledger, a receipt, or the journal already proved. Successful clips
    // join with the same guard. A planned write that was not read back
    // stays out.
    let mut due: Vec<ArchiveTarget> = Vec::new();
    let pending = outcome
        .plan
        .notes
        .iter()
        .filter(|planned| matches!(planned.action, PlanAction::ArchiveOnly))
        .map(|planned| &planned.note);
    let targets = outcome
        .written
        .iter()
        .map(|item| &item.note)
        .chain(pending)
        .map(ArchiveTarget::for_note)
        .chain(outcome.clips.archives.iter().cloned());
    for target in targets {
        if !due.iter().any(|known| known.id == target.id) {
            due.push(target);
        }
    }

    let mut statuses = ArchiveStatuses::new();
    let mut adapter_error = None;
    if !args.no_archive && !due.is_empty() {
        let spinner =
            (!is_json && !args.quiet).then_some("Archiving Google Keep notes");
        match run.client.archive(run.creds, &due, spinner) {
            Ok(results) => {
                for ArchiveTarget { id, .. } in due {
                    let status =
                        results.iter().find(|row| row.id == id).map_or_else(
                            || {
                                (
                                    ArchiveStatus::Error,
                                    Some(
                                        "adapter omitted the note".to_string(),
                                    ),
                                )
                            },
                            |row| (row.status, row.detail.clone()),
                        );
                    statuses.insert(id, status);
                }
            }
            Err(error) => {
                // Every note due for archive reports the one failure. The
                // writes are committed and journaled, so the next pull
                // archives them as pending without writing them again.
                statuses.extend(due.into_iter().map(|target| {
                    let detail = error.message().to_string();
                    (target.id, (ArchiveStatus::Error, Some(detail)))
                }));
                adapter_error = Some(error);
            }
        }
    }
    append_journal(outcome, &statuses, adapter_error.is_some());
    if adapter_error.is_none() {
        record_post_pull(run.config, run.notes, run.bob_dir, &statuses);
    }

    let ok = adapter_error.is_none()
        && outcome.failures.errors().next().is_none()
        && outcome.failed(&statuses) == 0;
    // One failed destination is one line, however many notes it holds back.
    for error in outcome.failures.errors() {
        ui::report_error("pull", error, "human");
    }
    if is_json {
        if args.quiet
            && let Some(error) = &adapter_error
        {
            eprintln!("bob gkeep pull: {}: {}", error.kind(), error.message());
            if let Some(hint) = error.hint() {
                eprintln!("  hint: {hint}");
            }
        }
        if !args.quiet || !ok {
            let error =
                adapter_error.as_ref().or(outcome.failures.errors().next());
            println!(
                "{}",
                json_pull_report(args, outcome, &statuses, ok, error)
            );
        }
    } else {
        if args.quiet {
            report_quiet_problems(outcome, &statuses);
        } else {
            print_human_report(args, outcome, &statuses, ok);
        }
        if let Some(error) = &adapter_error {
            ui::report_error("pull", error, "human");
        }
    }
    if ok {
        return 0;
    }
    let codes = outcome.failures.errors().map(GkeepError::exit_code);
    codes.max().unwrap_or(1).max(1)
}

/// `-q`: failures go to stderr, one line per note, and stdout stays empty.
fn report_quiet_problems(outcome: &Outcome, statuses: &ArchiveStatuses) {
    for planned in &outcome.plan.notes {
        let id = planned.note.id.as_str();
        if matches!(planned.action, PlanAction::Skip) {
            continue;
        }
        if let Some(report) = outcome.clips.for_id(id)
            && let ClipOutcome::FailedRetryable { kind, message } =
                &report.outcome
        {
            eprintln!(
                "bob gkeep pull: clip failed for {id} ({kind}: {message}): left in Keep for the next pull"
            );
        } else if let Some(hold) = outcome.pictures.hold(planned) {
            eprintln!("bob gkeep pull: {id}: {}", hold.detail());
        } else if outcome.is_task(planned) && !outcome.is_written(id) {
            match outcome.failures.of(id) {
                Some((dest, _)) => {
                    eprintln!("bob gkeep pull: NOT written to {dest}: {id}");
                }
                None => eprintln!(
                    "bob gkeep pull: NOT written: verification failed for {id}"
                ),
            }
        } else if let Some((status, detail)) = statuses.get(id)
            && !status.is_success()
        {
            let reason = detail
                .as_deref()
                .filter(|detail| !detail.is_empty())
                .unwrap_or(status.as_str());
            eprintln!("bob gkeep pull: NOT archived {id}: {reason}");
        }
    }
}

/// Journal `written` for verified writes and `archived` or
/// `archive_refused` for archives, each with the note its task is in.
fn append_journal(
    outcome: &Outcome,
    statuses: &ArchiveStatuses,
    adapter_crashed: bool,
) {
    let ts = current_ts();
    let record =
        |event, note: &KeepNote, path: String, status: Option<&str>| {
            JournalRecord {
                ts: ts.clone(),
                event,
                id: note.id.clone(),
                ref_: note_ref(&note.id),
                fp: note.content.fingerprint(),
                path,
                commit: outcome.commit.clone(),
                status: status.map(str::to_string),
                url: None,
                parent: None,
            }
        };
    let mut records: Vec<JournalRecord> = outcome
        .written
        .iter()
        .map(|item| {
            let path = item.dest.clone();
            record(JournalEvent::Written, &item.note, path, None)
        })
        .collect();
    if !adapter_crashed {
        for planned in &outcome.plan.notes {
            let Some((status, _)) = statuses.get(&planned.note.id) else {
                continue;
            };
            let event = if status.is_success() {
                JournalEvent::Archived
            } else {
                JournalEvent::ArchiveRefused
            };
            let path = outcome.destination(planned);
            let status = Some(status.as_str());
            records.push(record(event, &planned.note, path, status));
        }
    }
    if records.is_empty() {
        return;
    }
    if let Err(error) = Journal::append(&journal_path(), &records) {
        ui::warn(&format!("append the gkeep journal: {error}"));
    }
}

/// The report for a pull with nothing to do, ` · 2 pinned stays in Keep`
/// included.
fn print_nothing_to_pull(plan: &Plan, dry_run: bool) {
    let pinned = plan
        .notes
        .iter()
        .filter(|item| matches!(item.state, NoteState::Pinned))
        .count();
    let mut line = format!(
        "{} nothing to pull · Keep inbox is clear",
        Styler::detect().success_prefix(dry_run)
    );
    if pinned > 0 {
        line.push_str(&format!(" · {pinned} pinned stays in Keep"));
    }
    println!("{line}");
}

fn count_actionable(plan: &Plan) -> usize {
    plan.notes
        .iter()
        .filter(|item| item.state.is_actionable())
        .count()
}

fn print_dry_run(args: &PullArgs, outcome: &Outcome) -> i32 {
    let is_json = args.format.is_json();
    let plan = &outcome.plan;
    let pictures = &outcome.pictures;
    let styler = Styler::detect();
    // A held note fails the preview as it would fail the pull, so `-d`
    // answers whether downloads work.
    let held = plan
        .notes
        .iter()
        .filter_map(|planned| Some((planned, pictures.hold(planned)?)))
        .collect::<Vec<_>>();
    let exit_code = i32::from(!held.is_empty());
    if args.quiet {
        for (planned, hold) in &held {
            eprintln!("bob gkeep pull: {}: {}", planned.note.id, hold.detail());
        }
        if !is_json || held.is_empty() {
            return exit_code;
        }
    }
    if is_json {
        let statuses = ArchiveStatuses::new();
        let report =
            json_pull_report(args, outcome, &statuses, held.is_empty(), None);
        println!("{report}");
        return exit_code;
    }
    let actionable = count_actionable(plan);
    if actionable == 0 {
        print_nothing_to_pull(plan, true);
        return 0;
    }
    println!(
        "[dry-run] Google Keep → {} · {actionable} to pull",
        outcome.destinations()
    );
    for planned in &plan.notes {
        // URL-only rows lead with the display URL, not the note title.
        let title = if matches!(planned.action, PlanAction::CreateRef) {
            truncate_title(&report_display(planned))
        } else {
            outcome.title(planned)
        };
        if let Some(hold) = pictures.hold(planned) {
            println!("  {} {title}  {}", styler.yellow("!"), hold.row());
            continue;
        }
        let detail = match planned.action {
            PlanAction::Skip => format!(
                "skipped · {}",
                planned.skip_reason.as_deref().unwrap_or("skipped")
            ),
            PlanAction::Write | PlanAction::WriteRevision => {
                let suffix = outcome.written_suffix(planned);
                if args.no_archive {
                    format!("would write{suffix} · left in Keep (--no-archive)")
                } else {
                    format!("would write{suffix} · would archive")
                }
            }
            PlanAction::ArchiveOnly => {
                if args.no_archive {
                    "already in vault · left in Keep (--no-archive)".to_string()
                } else {
                    "would archive · already in vault".to_string()
                }
            }
            PlanAction::CreateRef => {
                dry_ref_detail(planned, &outcome.clips, args)
            }
        };
        let glyph = styler.dim("·");
        println!("  {glyph} {title}  {detail}");
    }
    // The items come grouped by destination.
    for items in outcome.written.chunk_by(|a, b| a.dest == b.dest) {
        println!("Markdown to insert under ## Tasks in {}:", items[0].dest);
        for line in batch::joined_markdown(items).lines() {
            println!("{}", styler.dim(&format!("│ {line}")));
        }
    }
    let would_clip = outcome.clips.reports.len();
    if would_clip > 0 {
        println!(
            "{would_clip} link{} would be clipped into the reading queue",
            if would_clip == 1 { "" } else { "s" },
        );
    }
    let archived = if args.no_archive {
        0
    } else {
        actionable - held.len()
    };
    let skipped = plan.notes.len() - actionable;
    let prefix = if held.is_empty() {
        styler.success_prefix(true)
    } else {
        format!("[dry-run] {}", styler.warning_prefix())
    };
    println!("{prefix} 0 written · {archived} archived · {skipped} skipped");
    hint_held_notes(held.len());
    exit_code
}

/// Name the way past pictures that keep failing to download.
fn hint_held_notes(held: usize) {
    if held > 0 {
        eprintln!(
            "warning {held} note{} in Keep until the images download; `bob gkeep pull -I` writes {} without them",
            if held == 1 { " stays" } else { "s stay" },
            if held == 1 { "it" } else { "them" },
        );
    }
}

fn truncate_title(title: &str) -> String {
    let available = style::terminal_width().saturating_sub(40).max(20);
    style::truncate(title, available)
}

/// The dry-run detail for a URL-only note: the offline verdict for
/// library hits, else the would-clip line, always naming the
/// selected/planned parent.
fn dry_ref_detail(
    planned: &PlannedNote,
    clips: &ClipSet,
    args: &PullArgs,
) -> String {
    let archive_suffix = if args.no_archive {
        " · left in Keep (--no-archive)"
    } else {
        " · would archive"
    };
    let Some(report) = clips.for_id(&planned.note.id) else {
        return format!("would clip → reading queue{archive_suffix}");
    };
    let parent = report.parent.as_str();
    if planned.titled_video_candidate {
        return format!(
            "Check video title → {parent} · otherwise task{archive_suffix}"
        );
    }
    let ClipOutcome::WouldClip { verdict } = &report.outcome else {
        return format!("would clip → {parent}");
    };
    match verdict.verdict {
        crate::native::url_routing::Verdict::InLibrary => {
            let title = verdict.title.as_deref().unwrap_or("untitled");
            match verdict.reading_state.as_deref() {
                Some(state) => format!(
                    "already in library: {title} ({state}) → {parent}{archive_suffix}"
                ),
                None => {
                    format!(
                        "already in library: {title} → {parent}{archive_suffix}"
                    )
                }
            }
        }
        crate::native::url_routing::Verdict::InIntake => {
            let path = verdict.path.as_deref().unwrap_or("intake");
            format!("already queued · {path} → {parent}{archive_suffix}")
        }
        crate::native::url_routing::Verdict::Legacy => {
            let path = verdict.path.as_deref().unwrap_or("library");
            format!(
                "in your library as a legacy note ({path}) · a fresh copy would be clipped → {parent}{archive_suffix}"
            )
        }
        crate::native::url_routing::Verdict::Unknown => {
            let message = verdict.message.as_deref().unwrap_or("unreadable");
            format!(
                "would clip → {parent} · library check unavailable: {message}{archive_suffix}"
            )
        }
        crate::native::url_routing::Verdict::NotFound => {
            format!("would clip → {parent}{archive_suffix}")
        }
    }
}

/// Display URL for a planned ref note without a clip report.
fn report_display(planned: &PlannedNote) -> String {
    planned
        .ref_intent
        .as_ref()
        .map(|intent| intent.display.clone())
        .unwrap_or_else(|| display_title(&planned.note))
}

/// Why a note was not archived, or `None` when it was.
fn not_archived(status: ArchiveStatus, detail: Option<&str>) -> Option<String> {
    let reason = match status {
        ArchiveStatus::Archived | ArchiveStatus::AlreadyArchived => {
            return None;
        }
        ArchiveStatus::Changed => "edited in Keep during pull",
        ArchiveStatus::Missing => "note is gone",
        ArchiveStatus::Error => detail
            .filter(|detail| !detail.is_empty())
            .unwrap_or("adapter error"),
    };
    Some(format!("NOT archived: {reason}"))
}

fn print_human_report(
    args: &PullArgs,
    outcome: &Outcome,
    statuses: &ArchiveStatuses,
    ok: bool,
) {
    let plan = &outcome.plan;
    let styler = Styler::detect();
    let actionable = count_actionable(plan);
    if actionable == 0 && ok {
        print_nothing_to_pull(plan, false);
        return;
    }
    println!(
        "Google Keep → {} · {actionable} to pull",
        outcome.destinations()
    );
    println!();
    for planned in &plan.notes {
        let id = planned.note.id.as_str();
        let status = statuses
            .get(id)
            .map(|(status, detail)| (*status, detail.as_deref()));
        let refused =
            status.and_then(|(status, detail)| not_archived(status, detail));
        let title = outcome.title(planned);
        match planned.action {
            PlanAction::Skip => {
                let reason =
                    planned.skip_reason.as_deref().unwrap_or("skipped");
                println!("  {} {title}  skipped · {reason}", styler.dim("·"));
            }
            PlanAction::ArchiveOnly => {
                let (glyph, detail) = match (refused, status) {
                    (Some(refused), _) => (styler.red("✗"), refused),
                    (None, Some(_)) => (
                        styler.green("✓"),
                        "archived · already in vault".to_string(),
                    ),
                    (None, None) if args.no_archive => (
                        styler.dim("·"),
                        "left in Keep (--no-archive)".to_string(),
                    ),
                    (None, None) => {
                        (styler.dim("·"), "would archive".to_string())
                    }
                };
                println!("  {glyph} {title}  {detail}");
            }
            PlanAction::CreateRef => {
                print_human_ref_row(args, outcome, planned, statuses, &styler);
            }
            PlanAction::Write | PlanAction::WriteRevision => {
                if let Some(hold) = outcome.pictures.hold(planned) {
                    println!(
                        "  {} {title}  {}",
                        styler.yellow("!"),
                        hold.row()
                    );
                    continue;
                }
                if !outcome.is_written(id) {
                    println!(
                        "  {} {title}  {}",
                        styler.red("✗"),
                        outcome.not_written(id)
                    );
                    continue;
                }
                // An edit during the pull is routine; the next pull adds it.
                let glyph = match status {
                    Some((ArchiveStatus::Changed, _)) => styler.yellow("!"),
                    _ if refused.is_some() => styler.red("✗"),
                    _ => styler.green("✓"),
                };
                let archive = refused.unwrap_or_else(|| {
                    match status {
                        _ if args.no_archive => "left in Keep (--no-archive)",
                        Some((ArchiveStatus::AlreadyArchived, _)) => {
                            "already archived"
                        }
                        Some(_) => "archived",
                        None => "archiving skipped",
                    }
                    .to_string()
                });
                println!(
                    "  {glyph} {title}  written{} · {archive}",
                    outcome.written_suffix(planned)
                );
            }
        }
    }
    println!();
    let archived = statuses
        .values()
        .filter(|(status, _)| status.is_success())
        .count();
    let skipped = plan
        .notes
        .iter()
        .filter(|item| matches!(item.action, PlanAction::Skip))
        .count();
    let prefix = if ok {
        styler.success_prefix(false)
    } else {
        styler.warning_prefix()
    };
    let written = &outcome.written;
    let mut summary = format!(
        "{prefix} {} written{}",
        written.len(),
        outcome
            .pictures
            .summary_suffix(written.iter().map(|item| &item.note)),
    );
    let clipped = outcome.clips.clipped();
    if clipped > 0 {
        summary.push_str(&format!(" · {clipped} clipped"));
    }
    summary.push_str(&format!(" · {archived} archived · {skipped} skipped"));
    if let Some(sha) = &outcome.commit {
        let short: String = sha.chars().take(7).collect();
        summary.push_str(&format!(" · vault commit {short}"));
    }
    println!("{summary}");
    let held = plan
        .notes
        .iter()
        .filter(|planned| outcome.pictures.hold(planned).is_some());
    hint_held_notes(held.count());
    // Changed notes get the documented next-pull hint on stderr.
    let changed = statuses
        .values()
        .filter(|(status, _)| *status == ArchiveStatus::Changed)
        .count();
    if changed > 0 {
        eprintln!(
            "warning {changed} note{} changed while pulling; {} in Keep and the next pull adds the revision",
            if changed == 1 { "" } else { "s" },
            if changed == 1 { "it stays" } else { "they stay" },
        );
    }
}

/// One human row for a URL-only note: the display URL, the clip
/// outcome, and the archive suffix.
fn print_human_ref_row(
    args: &PullArgs,
    outcome: &Outcome,
    planned: &PlannedNote,
    statuses: &ArchiveStatuses,
    styler: &Styler,
) {
    let id = planned.note.id.as_str();
    let display = truncate_title(&report_display(planned));
    let suffix = if args.no_archive {
        " · left in Keep (--no-archive)".to_string()
    } else {
        match statuses.get(id) {
            Some((status, detail)) => {
                let refused = not_archived(*status, detail.as_deref());
                format!(" · {}", refused.as_deref().unwrap_or("archived"))
            }
            None => " · archiving skipped".to_string(),
        }
    };
    // Why the task that replaces a clip is not in the vault.
    let unwritten = (!outcome.is_written(id)).then(|| outcome.not_written(id));
    let filed = format!(
        " → {}{}",
        outcome.destination(planned),
        outcome.remark(planned)
    );
    let Some(report) = outcome.clips.for_id(id) else {
        println!("  {} {display}  clip skipped", styler.dim("·"),);
        return;
    };
    let parent = report.parent.as_str();
    let listen_suffix = if report.intent.listen {
        " · Listen"
    } else {
        ""
    };
    let podcast_listen =
        report.intent.listen && report.intent.route_hint == RouteHint::Podcast;
    let audiobook_listen = report.intent.listen
        && report.intent.route_hint == RouteHint::Audiobook;
    let video_listen =
        report.intent.listen && report.intent.route_hint == RouteHint::Video;
    let already_audio_listen =
        podcast_listen || audiobook_listen || video_listen;
    let no_listen_hint = if already_audio_listen {
        let hint = if audiobook_listen {
            crate::native::highlights_ref::audible::listen_ignored_hint()
        } else if video_listen {
            crate::native::highlights_ref::youtube::listen_ignored_hint()
                .to_string()
        } else {
            crate::native::highlights_ref::spotify::SpotifyEpisode::listen_ignored_hint(
                &report.intent.cleaned,
            )
        };
        format!(" · {hint}")
    } else if report.intent.listen {
        match &report.outcome {
            ClipOutcome::AlreadyInLibrary { .. }
            | ClipOutcome::AlreadyQueued { .. } => format!(
                " · no new listen job was queued · to attach audio run: bob ref create {} -P {parent} -L",
                shell_quote_clip_url(&report.intent.cleaned),
            ),
            _ => String::new(),
        }
    } else {
        String::new()
    };
    match &report.outcome {
        ClipOutcome::Created {
            pdf, note, intake, ..
        } => {
            let audio_suffix = if already_audio_listen {
                no_listen_hint.as_str()
            } else if report.intent.listen {
                " · companion audio requested"
            } else {
                ""
            };
            match intake {
                CreatedIntake::Ingested { .. } => {
                    let note = note.as_deref().unwrap_or("ref note");
                    println!(
                        "  {} {display}{listen_suffix}  filed → {pdf} → {note} → {parent}{audio_suffix}{suffix}",
                        styler.green("✓"),
                    );
                }
                CreatedIntake::Queued { reason, detail } => {
                    if reason == "incomplete" {
                        let detail = if detail.is_empty() {
                            "stopped after moving into lib/".to_string()
                        } else {
                            detail.clone()
                        };
                        println!(
                            "  {} {display}{listen_suffix}  incomplete → {pdf} (stopped after moving into lib/; bob ref scan finishes it: {detail}) → {parent}{audio_suffix}{suffix}",
                            styler.green("✓"),
                        );
                    } else {
                        let queued = if detail.is_empty() {
                            reason.clone()
                        } else {
                            format!("{reason}: {detail}")
                        };
                        println!(
                            "  {} {display}{listen_suffix}  queued → {pdf} ({queued}) → {parent}{audio_suffix}{suffix}",
                            styler.green("✓"),
                        );
                    }
                }
            }
        }
        ClipOutcome::AlreadyInLibrary { note } => {
            println!(
                "  {} {display}{listen_suffix}  already in library · {note} → {parent}{no_listen_hint}{suffix}",
                styler.green("✓"),
            );
        }
        ClipOutcome::AlreadyQueued { pdf } => {
            println!(
                "  {} {display}{listen_suffix}  already queued · {pdf} → {parent}{no_listen_hint}{suffix}",
                styler.green("✓"),
            );
        }
        ClipOutcome::FailedRetryable { kind, .. } => {
            println!(
                "  {} {display}  clip failed ({kind}) · left in Keep for the next pull",
                styler.yellow("!"),
            );
        }
        ClipOutcome::FailedPermanent { kind, .. } => {
            if let Some(unwritten) = unwritten {
                println!(
                    "  {} {display}  clip failed ({kind}) · {unwritten}",
                    styler.red("✗"),
                );
                return;
            }
            println!(
                "  {} {display}  clip failed ({kind}) · written as a task with a ⚠️ note{filed}{suffix}",
                styler.green("✓"),
            );
        }
        ClipOutcome::TitleMismatch => {
            if let Some(unwritten) = unwritten {
                println!(
                    "  {} {display}  title mismatch · {unwritten}",
                    styler.red("✗"),
                );
                return;
            }
            println!(
                "  {} {display}  title mismatch · written as a task{filed}{suffix}",
                styler.green("✓"),
            );
        }
        ClipOutcome::RepeatTimestamp { note, seconds, .. } => {
            if let Some(unwritten) = unwritten {
                println!(
                    "  {} {display}{listen_suffix}  repeat timestamp · {unwritten}",
                    styler.red("✗"),
                );
                return;
            }
            let stamp =
                crate::native::highlights_ref::youtube::format_timestamp(
                    *seconds,
                );
            println!(
                "  {} {display}{listen_suffix}  repeat timestamp ({stamp}) · task linked to {note}{filed}{no_listen_hint}{suffix}",
                styler.green("✓"),
            );
        }
        ClipOutcome::WouldClip { .. } => {
            println!(
                "  {} {display}{listen_suffix}  would clip → {parent}",
                styler.dim("·"),
            );
        }
    }
}

/// The per-note `clip` object for a URL-only note, with the
/// selected/planned parent and listen bit additively (schema stays 1).
fn clip_json(report: &ClipReport) -> serde_json::Value {
    let mut value = json!({
        "url": report.intent.cleaned,
        "display": report.intent.display,
        "outcome": report.outcome.as_str(),
        "parent": report.parent,
    });
    if report.intent.listen {
        value["listen"] = json!(true);
        if report.intent.route_hint == RouteHint::Podcast {
            value["listen_hint"] = json!(
                crate::native::highlights_ref::spotify::SpotifyEpisode::listen_ignored_hint(
                    &report.intent.cleaned,
                )
            );
        } else if report.intent.route_hint == RouteHint::Audiobook {
            value["listen_hint"] = json!(
                crate::native::highlights_ref::audible::listen_ignored_hint()
            );
        } else if report.intent.route_hint == RouteHint::Video {
            value["listen_hint"] = json!(
                crate::native::highlights_ref::youtube::listen_ignored_hint()
            );
        } else {
            // Unchanged marked outcomes carry the explicit no-new-listen
            // retry command, matching capture's `ref.listen_hint`.
            match &report.outcome {
                ClipOutcome::AlreadyInLibrary { .. }
                | ClipOutcome::AlreadyQueued { .. } => {
                    value["listen_hint"] = json!(format!(
                        "no new listen job was queued · to attach audio run: bob ref create {} -P {} -L",
                        shell_quote_clip_url(&report.intent.cleaned),
                        report.parent,
                    ));
                }
                _ => {}
            }
        }
    }
    match &report.outcome {
        ClipOutcome::Created {
            pdf,
            note,
            intake,
            route,
        } => {
            value["pdf"] = json!(pdf);
            value["route"] = json!(route);
            match intake {
                CreatedIntake::Ingested { .. } => {
                    value["intake"] = json!("ingested");
                    if let Some(note) = note {
                        value["note"] = json!(note);
                    }
                }
                CreatedIntake::Queued { reason, .. } => {
                    value["intake"] = json!("queued");
                    value["queue_reason"] = json!(reason);
                }
            }
        }
        ClipOutcome::AlreadyQueued { pdf } => {
            value["pdf"] = json!(pdf);
        }
        ClipOutcome::AlreadyInLibrary { note } => {
            value["existing"] = json!(note);
        }
        ClipOutcome::FailedRetryable { kind, message }
        | ClipOutcome::FailedPermanent { kind, message, .. } => {
            value["error"] = json!({
                "kind": kind,
                "message": message,
                "retryable": matches!(
                    report.outcome,
                    ClipOutcome::FailedRetryable { .. }
                ),
            });
        }
        ClipOutcome::RepeatTimestamp { note, url, seconds } => {
            value["existing"] = json!(note);
            value["timestamped_url"] = json!(url);
            value["shared_at_seconds"] = json!(seconds);
        }
        ClipOutcome::TitleMismatch | ClipOutcome::WouldClip { .. } => {}
    }
    value
}

fn json_pull_report(
    args: &PullArgs,
    outcome: &Outcome,
    statuses: &ArchiveStatuses,
    ok: bool,
    error: Option<&GkeepError>,
) -> serde_json::Value {
    let Outcome {
        plan,
        clips,
        pictures,
        ..
    } = outcome;
    // Dry runs write nothing: every note reports `written: false`.
    let dry = args.dry_run;
    let notes: Vec<serde_json::Value> = plan
        .notes
        .iter()
        .map(|planned| {
            let id = planned.note.id.as_str();
            let (archive, detail) = match statuses.get(id) {
                Some((status, detail)) => (status.as_str(), detail.clone()),
                None => (
                    if matches!(planned.action, PlanAction::Skip)
                        || args.no_archive
                    {
                        "not_requested"
                    } else {
                        "not_attempted"
                    },
                    pictures.hold(planned).map(|hold| hold.detail()).or_else(
                        || {
                            let (_, error) = outcome.failures.of(id)?;
                            Some(error.message().to_string())
                        },
                    ),
                ),
            };
            // `ref` stays the short selection id; the clip outcome for
            // URL-only notes rides alongside as `clip`.
            let mut note = json!({
                "id": planned.note.id,
                "ref": note_ref(&planned.note.id),
                "title": display_title(&planned.note),
                "state": planned.state.as_str(),
                "action": planned.action.as_str(),
                "skip_reason": planned.skip_reason,
                "destination": outcome
                    .is_task(planned)
                    .then(|| outcome.destination(planned)),
                "written": !dry && outcome.is_written(id),
                "archive": archive,
                "detail": detail,
                "images": pictures.json(planned, dry),
            });
            // A note that was filed before has nothing left to route.
            if !matches!(planned.action, PlanAction::ArchiveOnly)
                && !matches!(
                    planned.state,
                    NoteState::Empty | NoteState::Archived
                )
                && let Some(route) = outcome.routes.of(id).json(&planned.note)
            {
                note["route"] = route;
            }
            if matches!(planned.action, PlanAction::CreateRef)
                && let Some(report) = clips.for_id(id)
            {
                let mut clip = clip_json(report);
                if planned.titled_video_candidate {
                    clip["titled_video_candidate"] = json!(true);
                }
                note["clip"] = clip;
            }
            note
        })
        .collect();
    let written = if dry { &[] } else { outcome.written.as_slice() };
    let archived = statuses
        .values()
        .filter(|(status, _)| status.is_success())
        .count();
    let skipped = plan
        .notes
        .iter()
        .filter(|item| matches!(item.action, PlanAction::Skip))
        .count();
    let mut document = json!({
        "schema_version": 1,
        "ok": ok,
        "dry_run": args.dry_run,
        "archive_enabled": !args.no_archive,
        "commit_enabled": !args.no_commit,
        "target": outcome.target,
        "commit": outcome.commit,
        "notes": notes,
        "markdown": outcome.markdown(),
        "summary": {
            "written": written.len(),
            "archived": archived,
            "skipped": skipped,
            "failed": outcome.failed(statuses),
            "refs": {
                "clipped": clips.count("created"),
                "already_in_library": clips.count("already_in_library"),
                "already_queued": clips.count("already_queued"),
                "failed_retryable": clips.count("failed_retryable"),
                "failed_permanent": clips.count("failed_permanent"),
            },
            "images": pictures.summary_json(
                plan,
                written.iter().map(|item| &item.note),
            ),
        }
    });
    if let Some(error) = error {
        document["error"] = json!({
            "kind": error.kind(),
            "message": error.message(),
            "hint": error.hint(),
        });
    }
    document
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn pull_lock_tolerates_a_momentary_status_probe() {
        let dir = tempfile::tempdir().expect("temp dir");
        let _state = crate::native::env::TestEnvGuard::set(&[(
            "XDG_STATE_HOME",
            Some(dir.path().as_os_str()),
        )]);
        let path = pull_lock_path();
        fs::create_dir_all(path.parent().expect("lock dir")).expect("mkdir");
        let probe = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .expect("open probe");
        FileExt::try_lock_shared(&probe).expect("shared probe lock");
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(probe);
        });
        let started = Instant::now();
        let guard = acquire_pull_lock().expect("retries past the probe");
        assert!(started.elapsed() >= Duration::from_millis(300));
        releaser.join().expect("releaser thread");
        drop(guard);
    }

    #[test]
    fn prompt_accepts_default_reprompts_unknown_and_stops_on_eof() {
        let dir = tempfile::tempdir().expect("temp dir");
        let bob_dir = dir.path();
        std::fs::write(bob_dir.join("sase.md"), "---\ntype: [[area]]\n---\n")
            .expect("sase parent");
        // Enter accepts the sticky default.
        let mut enter = Cursor::new("\n");
        match prompt_keep_parent_from(
            bob_dir,
            &mut enter,
            "example.com/a",
            "gkeep_inbox",
        ) {
            PromptAnswer::Parent(parent) => assert_eq!(parent, "gkeep_inbox"),
            PromptAnswer::Eof => panic!("Enter should accept the default"),
        }
        // Unknown names re-prompt with hints, then accept the next answer.
        let mut retry = Cursor::new("nope\nsase\n");
        match prompt_keep_parent_from(
            bob_dir,
            &mut retry,
            "example.com/b",
            "gkeep_inbox",
        ) {
            PromptAnswer::Parent(parent) => assert_eq!(parent, "sase"),
            PromptAnswer::Eof => panic!("valid answer should resolve"),
        }
        // EOF uses the default without looping.
        let mut eof = Cursor::new("");
        match prompt_keep_parent_from(
            bob_dir,
            &mut eof,
            "example.com/c",
            "sase",
        ) {
            PromptAnswer::Parent(_) => panic!("EOF should not resolve"),
            PromptAnswer::Eof => {}
        }
    }

    #[test]
    fn git_ancestor_checks_dot_git_files_and_dirs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        assert!(!has_git_ancestor(root));
        let sub = root.join("a").join("b");
        std::fs::create_dir_all(&sub).expect("mkdir");
        assert!(!has_git_ancestor(&sub));
        std::fs::create_dir_all(root.join(".git")).expect("mkdir .git");
        assert!(has_git_ancestor(root));
        assert!(has_git_ancestor(&sub));
        std::fs::remove_dir_all(root.join(".git")).expect("rm .git");
        std::fs::write(root.join(".git"), "gitdir: elsewhere\n")
            .expect("write .git file");
        assert!(has_git_ancestor(root));
        assert!(has_git_ancestor(&sub));
    }
}
