//! `bob gkeep sync`: hand tagged Keep notes to agents.
//!
//! A note with `##` and a `#+name` becomes one task with `#agent`, a block
//! ID, and its `sase` block, in the note its tags name. `bob agents` takes it
//! from there, as it does for any task Bryan writes. The note itself stays in
//! Keep.
//!
//! One note starts one agent, ever. The receipt that names the task is
//! prepared before the task is written, so whatever a crash leaves behind,
//! the next run finds the task instead of filing a second one. Only the
//! `agents.writer` host runs this, and never an agent.
//!
//! The title of each note says how far it has got. Those marks are the last
//! thing a run writes, and nothing but decoration: see [`super::titles`].
//!
//! The command is made for cron. It never prompts, a busy moment is not a
//! failure, and Keep has to be out of reach for a while before a run says so
//! with its exit code.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};

use super::{
    adapter::{AdapterClient, Credentials},
    batch::{self, BatchWriter, Failures, RecoveryScope, WriteItem},
    config::GkeepConfig,
    images::Pictures,
    imports::{self, Handoff, ImportEntry, Store},
    ledger::{Journal, JournalEvent, JournalRecord, Ledger},
    marks::{Mark, MarkKind},
    model::{KeepNote, RetitleResult, RetitleStatus, RetitleTarget},
    plan::{self, NoteState, Plan, PlanAction, PlanOptions, PlannedNote},
    pull,
    render::{display_title, render_note},
    route::Routes,
    stage::{AgentTask, Progress, Stage, Stages},
    status,
    status_cache::{self, Failure, StatusCache, SIGN_IN},
    sync_report,
    tags::{self, TagProblem, TagProblemKind},
    titles::{Edit, Titles, Wanted},
    ui, GkeepError, SyncArgs,
};
use crate::native::{
    capture_block_ids::mint_block_id,
    collect_done::{self, ArchivePairIndex},
    config as bob_config,
    config::WriterPin,
    note_tasks, ob,
    vault_sync::hostname_slug,
    writer_pin,
};

const COMMAND: &str = "sync";

/// A note is handed over once nothing about it has changed for this long.
const QUIET: TimeDelta = TimeDelta::minutes(2);

/// How long Keep can be out of reach before a run fails.
const PATIENCE: TimeDelta = TimeDelta::minutes(15);

/// How long Google can leave a sign-in unfinished before a run fails. The
/// first retry comes after half an hour, so one of them fits in here.
const SIGN_IN_PATIENCE: TimeDelta = TimeDelta::minutes(60);

/// How long a run waits for vault maintenance, which often starts on the same
/// minute.
const VAULT_WAIT: Duration = Duration::from_secs(30);

/// Why a note is not handed over: a stable code and a few words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reason {
    pub(super) code: &'static str,
    pub(super) text: String,
}

impl Reason {
    fn new(code: &'static str, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
        }
    }
}

/// What a run makes of one note that asks for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Standing {
    /// Its task goes in now.
    HandOver,
    /// An interrupted run may have filed it. Only recovery can tell.
    Unsettled,
    /// An earlier run handed it over.
    WithAgent(AgentTask),
    /// A later run hands it over.
    Waiting(Reason),
    /// It is never handed over the way it is.
    Held(Reason),
    /// Bryan has to change the note first.
    Problem(TagProblem),
}

/// One note, and where it stands.
#[derive(Debug, Clone)]
pub(super) struct Candidate {
    pub(super) planned: PlannedNote,
    pub(super) standing: Standing,
}

/// What a run is about to report. A dry run fills `written` with the tasks it
/// would write.
#[derive(Default)]
pub(super) struct Outcome {
    pub(super) candidates: Vec<Candidate>,
    pub(super) routes: Routes,
    pub(super) pictures: Pictures,
    pub(super) written: Vec<WriteItem>,
    /// Keep ids of tasks that could not be read back.
    pub(super) unverified: Vec<String>,
    pub(super) failures: Failures,
    pub(super) commit: Option<String>,
    /// Keep id to the mark its title got from this run, or `None` for one
    /// that lost its mark. A dry run has the ones it would change.
    pub(super) marked: BTreeMap<String, Option<Mark>>,
    /// Why some titles are not up to date.
    pub(super) title_error: Option<GkeepError>,
}

/// A run that had nothing to answer for and stopped early. It exits 0.
#[derive(Debug)]
pub(super) struct Skipped {
    pub(super) reason: &'static str,
    pub(super) message: String,
}

impl Skipped {
    fn new(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }

    fn busy(what: &str) -> Self {
        Self::new("busy", format!("{what} is running · the next sync retries"))
    }
}

/// How a run ended when nothing went wrong with it as a whole.
enum Finished {
    Skipped(Skipped),
    Done(Box<Outcome>),
}

pub(crate) fn run(args: &SyncArgs) -> i32 {
    match sync(args) {
        Ok(Finished::Skipped(skipped)) => {
            sync_report::print_skipped(args, &skipped);
            0
        }
        Ok(Finished::Done(outcome)) => sync_report::print(args, &outcome),
        Err(error) => ui::report_error(COMMAND, &error, args.error_format()),
    }
}

fn sync(args: &SyncArgs) -> Result<Finished, GkeepError> {
    // Everything up to the token read is settled without contacting Keep.
    let by_hand = !args.id.is_empty();
    let config = if by_hand {
        Some(GkeepConfig::resolve(None)?)
    } else {
        GkeepConfig::resolve_optional()?.filter(GkeepConfig::sync)
    };
    let Some(config) = config else {
        return Ok(Finished::Skipped(Skipped::new(
            "off",
            "gkeep.sync is off · `-i REF` hands over one note anyway",
        )));
    };
    let machine = require_writer()?;
    // Ask about a task like the ones this run writes, before Keep is touched.
    batch::refuse_agent_requests(COMMAND, "", "- [ ] #task Keep #agent\n")?;
    let _turn = if args.dry_run {
        None
    } else {
        match take_turn()? {
            Ok(turn) => Some(turn),
            Err(skipped) => return Ok(Finished::Skipped(skipped)),
        }
    };
    let token = match remembered_refusal(&config)? {
        Ok(token) => token,
        Err(skipped) => return Ok(Finished::Skipped(skipped)),
    };

    let show_progress = !args.format.is_json() && !args.quiet;
    let client = AdapterClient::resolve(&config)?;
    let started_at = ui::now_utc();
    let unanswered = |error: GkeepError, sent: Option<&Credentials>| {
        StatusCache::record_failure(&config, &error, sent, started_at);
        out_of_reach(&config, error, started_at).map(Finished::Skipped)
    };
    let creds = match token.map_or_else(|| config.read_token_unattended(), Ok) {
        Ok(token) => Credentials::from_config(&config, &token),
        Err(error) => return unanswered(error, None),
    };
    let label = show_progress.then_some("Reading Google Keep");
    let notes = match client.snapshot(&creds, false, label) {
        Ok(notes) => notes,
        Err(error) => return unanswered(error, Some(&creds)),
    };
    let bob_dir = args.bob_dir();
    record_observation(&config, &notes, &bob_dir, started_at);
    if by_hand {
        plan::resolve_ids(&notes, &args.id)?;
    }

    let run = Run {
        args,
        bob_dir: &bob_dir,
        notes: &notes,
        machine: &machine,
        started_at,
    };
    let history = History::read(&bob_dir)?;
    let routes = Routes::read(&bob_dir, &notes);
    let candidates = run.candidates(&history, &routes)?;
    // Pictures come first, outside the vault lock. A note that an interrupted
    // run may have filed needs its own as well, in case it did not.
    let pictures = Pictures::download(
        &client,
        &creds,
        &to_write(&candidates, |standing| {
            matches!(standing, Standing::HandOver | Standing::Unsettled)
        }),
        show_progress,
    );
    let mut outcome = Outcome {
        candidates,
        routes,
        pictures,
        ..Outcome::default()
    };
    if args.dry_run {
        run.preview(&mut outcome)?;
        if config.marks() {
            let edits = run.title_edits(&outcome, &history.journal);
            outcome.marked = edits
                .into_iter()
                .filter(Edit::is_due)
                .map(|edit| (edit.id, edit.mark))
                .collect();
        }
        return Ok(Finished::Done(Box::new(outcome)));
    }

    outcome.hold_for_pictures();
    let writing = outcome.destinations();
    let child_env = ob::child_env();
    let git =
        pull::is_git_worktree(&bob_dir, &child_env)?.then_some(&child_env);
    if !writing.is_empty()
        || !history.unfinished().is_empty()
        || run.owes_commit(&history.store, git)?
    {
        let Some(vault) = wait_for_vault()? else {
            return Ok(Finished::Skipped(Skipped::busy("vault maintenance")));
        };
        run.write_vault(&mut outcome, &history, &writing, git)?;
        drop(vault);
        journal(&outcome);
        // Count again, now that the new tasks are in the vault.
        record_observation(&config, &notes, &bob_dir, started_at);
    }
    // Every task is in the vault and committed by now.
    if config.marks() {
        let edits = run.title_edits(&outcome, &history.journal);
        let updated = run.update_titles(&mut outcome, &edits, |due| {
            let label = show_progress.then_some("Updating titles in Keep");
            client.retitle(&creds, due, label)
        });
        if let Err(error) = updated {
            // The status badge shows it, and a rate limit has to be waited
            // out.
            StatusCache::record_failure(
                &config,
                &error,
                Some(&creds),
                ui::now_utc(),
            );
            outcome.title_error = Some(error);
        }
    }
    // One note by hand says nothing about the crontab.
    if !by_hand && outcome.exit_code() == 0 {
        StatusCache::record_sync(&config, started_at);
    }
    Ok(Finished::Done(Box::new(outcome)))
}

/// The host that starts agents, as `agents.writer` names it.
pub(super) fn configured_writer() -> Result<Option<String>, GkeepError> {
    let agents = bob_config::load_agents_config(&bob_config::config_path())
        .map_err(|error| GkeepError::setup("config", error.to_string()))?;
    match agents.writer {
        WriterPin::Invalid(message) => {
            Err(GkeepError::setup("config", message))
        }
        writer => Ok(writer.host().map(str::to_string)),
    }
}

/// This host's name, when it is the one that starts agents.
fn require_writer() -> Result<String, GkeepError> {
    let writer = configured_writer()?;
    writer_pin::check_writer("agents.writer", writer.as_deref()).map_err(
        |refusal| GkeepError::setup("not_writer", refusal.message()),
    )?;
    Ok(hostname_slug())
}

/// The lock that keeps Keep runs apart, unless something is already busy.
fn take_turn() -> Result<Result<std::fs::File, Skipped>, GkeepError> {
    let Some(turn) = pull::acquire_pull_lock()? else {
        return Ok(Err(Skipped::busy("another Keep run")));
    };
    if status::check_lock_taken() {
        return Ok(Err(Skipped::busy("a Keep status check")));
    }
    // Only a look: the real lock comes after Keep has answered.
    if wait_for_vault()?.is_none() {
        return Ok(Err(Skipped::busy("vault maintenance")));
    }
    Ok(Ok(turn))
}

/// The vault lock, or `None` when maintenance keeps it.
fn wait_for_vault() -> Result<Option<ob::MaintenanceLock>, GkeepError> {
    match ob::acquire_lock_waiting(vault_wait(), || {}) {
        Ok(lock) => Ok(Some(lock)),
        Err(ob::LockWaitError::Timeout { .. }) => Ok(None),
        Err(error) => Err(GkeepError::runtime(
            "lock",
            format!("acquire vault maintenance lock: {error}"),
        )),
    }
}

/// [`VAULT_WAIT`], which tests shorten in debug builds.
fn vault_wait() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(millis) =
        crate::native::env::var("BOB_GKEEP_TEST_VAULT_WAIT_MS")
            .ok()
            .and_then(|value| value.trim().parse().ok())
    {
        return Duration::from_millis(millis);
    }
    VAULT_WAIT
}

/// What the last failure still forbids: Google's rate limit has to pass, and
/// a failed sign-in only gets worse with every try. A refused one waits for
/// another token. When that has come, it is returned for this run to use.
fn remembered_refusal(
    config: &GkeepConfig,
) -> Result<Result<Option<String>, Skipped>, GkeepError> {
    let Some(failure) = StatusCache::load(config).failure else {
        return Ok(Ok(None));
    };
    let now = ui::now_utc();
    let backoff = status::backoff_end(&failure).filter(|end| *end > now);
    match (failure.state.as_str(), backoff) {
        ("auth", _) => status::replacement_token(config, &failure)
            .map(|token| Ok(Some(token)))
            .ok_or_else(|| {
                let hint = failure.hint.as_deref().unwrap_or(LOGIN_HINT);
                GkeepError::runtime("auth", failure.message.clone())
                    .with_hint(hint)
            }),
        ("rate_limited", Some(end)) => Ok(Err(rate_limited(end))),
        (_, Some(end)) if failure.kind == SIGN_IN => {
            unfinished_sign_in(&failure, end, now).map(Err)
        }
        _ => Ok(Ok(None)),
    }
}

const LOGIN_HINT: &str = "run `bob gkeep login`";

/// What a sign-in that Google did not finish amounts to: nothing yet, because
/// it may pass by itself, and a failure with a fix once it has lasted.
fn unfinished_sign_in(
    failure: &Failure,
    until: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<Skipped, GkeepError> {
    if !began_within(failure, SIGN_IN_PATIENCE, now) {
        return Err(GkeepError::runtime(SIGN_IN, failure.message.clone())
            .with_hint(LOGIN_HINT));
    }
    let until = status::Clock::current().hhmm(until);
    Ok(Skipped::new(
        SIGN_IN,
        format!("{} · retries after {until}", failure.message),
    ))
}

/// Whether the trouble is younger than `patience`.
fn began_within(
    failure: &Failure,
    patience: TimeDelta,
    now: DateTime<Utc>,
) -> bool {
    status_cache::parse_utc(&failure.since)
        .is_some_and(|since| now - since < patience)
}

fn rate_limited(until: DateTime<Utc>) -> Skipped {
    let until = status::Clock::current().hhmm(until);
    Skipped::new(
        "rate_limited",
        format!("Google is limiting Keep requests · retries after {until}"),
    )
}

/// What a run without an answer from Keep amounts to. A short outage is
/// nobody's problem; one that lasts is a failure with a fix.
fn out_of_reach(
    config: &GkeepConfig,
    error: GkeepError,
    now: DateTime<Utc>,
) -> Result<Skipped, GkeepError> {
    let failure = StatusCache::load(config).failure;
    let reason = match error.kind() {
        "rate_limit" => {
            // Without a record of it, the next run would ask Google again.
            let end = failure.as_ref().and_then(status::backoff_end);
            return end.map(rate_limited).ok_or(error);
        }
        SIGN_IN => {
            let failure = failure.filter(|failure| failure.kind == SIGN_IN);
            let end = failure.as_ref().and_then(status::backoff_end);
            return match failure.zip(end) {
                Some((failure, end)) => unfinished_sign_in(&failure, end, now),
                None => Err(error),
            };
        }
        // Another command is downloading the notes that this run needs.
        "lock" => return Ok(Skipped::busy("another Keep download")),
        "network" | "timeout" => "offline",
        "locked" => "locked",
        _ => return Err(error),
    };
    let error = if reason == "locked" {
        error.with_hint(&format!(
            "run `bob gkeep list` once in a terminal on {}",
            hostname_slug()
        ))
    } else {
        error
    };
    if !failure.is_some_and(|failure| began_within(&failure, PATIENCE, now)) {
        return Err(error);
    }
    let hint = error
        .hint()
        .map_or_else(String::new, |hint| format!(" · {hint}"));
    Ok(Skipped::new(reason, format!("{}{hint}", error.message())))
}

/// Refresh the cached count that `bob gkeep status` prints.
fn record_observation(
    config: &GkeepConfig,
    notes: &[KeepNote],
    bob_dir: &Path,
    started_at: DateTime<Utc>,
) {
    if let Some(observation) = status_cache::observe_default(
        config, notes, bob_dir, started_at, COMMAND,
    ) {
        StatusCache::record_observation(config, observation);
    }
}

/// Everything that says a note was imported before.
struct History {
    ledger: Ledger,
    journal: Journal,
    store: Store,
}

impl History {
    fn read(bob_dir: &Path) -> Result<Self, GkeepError> {
        Self::with_store(bob_dir, pull::read_store(bob_dir)?)
    }

    fn with_store(bob_dir: &Path, store: Store) -> Result<Self, GkeepError> {
        Ok(Self {
            ledger: pull::scan_ledger(bob_dir)?,
            journal: pull::read_journal()?,
            store,
        })
    }

    /// Whether some import finished for the note, whatever it said then.
    fn knows(&self, id: &str) -> bool {
        imports::has_verified_id(&self.store, id)
            || self.ledger.has_id(id)
            || self.journal.has_id(id)
    }

    /// The Keep ids an interrupted pull or sync may have filed.
    fn unfinished(&self) -> BTreeSet<&str> {
        imports::unfinished(&self.store)
            .into_iter()
            .filter(|(_, file)| !file.is_migration())
            .flat_map(|(_, file)| &file.entries)
            .map(|entry| entry.id.as_str())
            .collect()
    }
}

/// What one run works with once Keep has answered.
struct Run<'a> {
    args: &'a SyncArgs,
    bob_dir: &'a Path,
    /// Every note in the snapshot, tagged or not.
    notes: &'a [KeepNote],
    /// The machine a note without a `#@machine` goes to.
    machine: &'a str,
    /// When Keep was asked. Edits after this are not in `notes`.
    started_at: DateTime<Utc>,
}

impl Run<'_> {
    /// The notes this run is about, oldest first, and where each one stands.
    fn candidates(
        &self,
        history: &History,
        routes: &Routes,
    ) -> Result<Vec<Candidate>, GkeepError> {
        let options = PlanOptions {
            ids: self.args.id.clone(),
            ..PlanOptions::default()
        };
        let plan = plan::classify_with_imports(
            self.notes,
            &history.ledger,
            &history.journal,
            &history.store,
            // A sync has its own idea of where these notes stand.
            &Stages::default(),
            &options,
        );
        let stages = Stages::read(
            self.bob_dir,
            plan.notes.iter().map(|planned| &planned.note),
            routes,
            &history.store,
        )?;
        let candidates = plan.notes.into_iter().filter_map(|mut planned| {
            let stage = stages.of(&planned.note.id);
            let standing = self.standing(&planned.note, stage, history)?;
            // A sync has its own idea of what is new.
            if matches!(standing, Standing::HandOver | Standing::Unsettled) {
                planned.state = NoteState::New;
                planned.action = PlanAction::Write;
                planned.skip_reason = None;
            }
            Some(Candidate { planned, standing })
        });
        Ok(candidates.collect())
    }

    /// Where `note` stands, or `None` when it has nothing to do with agents.
    fn standing(
        &self,
        note: &KeepNote,
        stage: Option<&Stage>,
        history: &History,
    ) -> Option<Standing> {
        let held =
            |code, text: &str| Some(Standing::Held(Reason::new(code, text)));
        // A half-typed tag is not a problem yet.
        let quiet = note
            .last_change()
            .is_some_and(|changed| self.started_at - changed >= QUIET);
        let mark = note.mark().map(Mark::kind);
        let stage = match stage {
            Some(Stage::WithAgent(task)) => {
                return Some(Standing::WithAgent(task.clone()));
            }
            Some(stage) => stage,
            None => {
                // Bryan gave up on the tags that Bob complained about.
                let outdated = quiet
                    && !note.shared
                    && !note.pinned
                    && mark == Some(MarkKind::Problem);
                let missing = if tags::read(note).agent() {
                    "## needs #+project"
                } else {
                    "no ## tag"
                };
                // Otherwise only a note named with `-i` needs to hear why
                // nothing happens.
                return (outdated || !self.args.id.is_empty())
                    .then(|| held("not_tagged", missing))
                    .flatten();
            }
        };
        if note.shared {
            return held("shared", "shared notes never start an agent");
        }
        if note.pinned {
            return held("pinned", "pinned");
        }
        if note.archived {
            return held("archived", "archived");
        }
        // Without a receipt, such a note is a copy or the vault is behind.
        if mark.is_some_and(MarkKind::needs_receipt) {
            return held("marked", "its title starts with one of Bob's marks");
        }
        if history
            .store
            .iter()
            .flat_map(|(_, file)| &file.entries)
            .any(|entry| {
                entry.id == note.id
                    && entry.state == imports::EntryState::Prepared
            })
        {
            return Some(Standing::Unsettled);
        }
        if !quiet {
            return Some(Standing::Waiting(Reason::new(
                "recent_edit",
                "edited in the last 2 minutes",
            )));
        }
        if history.knows(&note.id) {
            return Some(Standing::Problem(TagProblem::new(
                TagProblemKind::AlreadyTask,
                "Already a task",
                "add #agent in Obsidian",
            )));
        }
        Some(match stage {
            Stage::Problem(problem) => Standing::Problem(problem.clone()),
            Stage::Waiting | Stage::WithAgent(_) => Standing::HandOver,
        })
    }

    /// Whether a handed-over note's receipt never reached Git, because the run
    /// that wrote it stopped before its commit.
    fn owes_commit(
        &self,
        store: &Store,
        git: Option<&ob::ChildEnv>,
    ) -> Result<bool, GkeepError> {
        let Some(child_env) = git else {
            return Ok(false);
        };
        for (path, file) in store {
            if !file.entries.iter().any(|entry| self.is_handoff(entry)) {
                continue;
            }
            let receipt = imports::vault_rel(self.bob_dir, path);
            if !imports::matches_head(self.bob_dir, child_env, &receipt)
                .map_err(|error| GkeepError::runtime("commit", error))?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether `entry` handed over a note that is still in Keep.
    fn is_handoff(&self, entry: &ImportEntry) -> bool {
        entry.handoff.is_some()
            && self.notes.iter().any(|note| note.id == entry.id)
    }

    /// Work out what a real run would write, without locks or writes.
    fn preview(&self, outcome: &mut Outcome) -> Result<(), GkeepError> {
        outcome.pictures.preview(
            self.bob_dir,
            &to_write(&outcome.candidates, |standing| {
                *standing == Standing::HandOver
            }),
        );
        outcome.hold_for_pictures();
        let minter = Minter::new(self.bob_dir);
        for (dest, planned) in outcome.by_destination() {
            let path = self.bob_dir.join(&dest);
            let contents = std::fs::read(&path).map_err(|error| {
                GkeepError::runtime(
                    "vault",
                    format!("read {}: {error}", path.display()),
                )
            })?;
            let contents = String::from_utf8_lossy(&contents);
            let items = self.render(
                outcome,
                &minter,
                &dest,
                &planned,
                &contents,
                pull::note_indent(&path),
            )?;
            outcome.written.extend(items);
        }
        Ok(())
    }

    /// The part of a run that needs the vault lock: settle what earlier runs
    /// left, write one batch per destination, and commit it all at once.
    ///
    /// History and names are read again here, because another machine's
    /// receipts can have arrived since Keep was asked.
    fn write_vault(
        &self,
        outcome: &mut Outcome,
        before: &History,
        writing: &BTreeSet<String>,
        git: Option<&ob::ChildEnv>,
    ) -> Result<(), GkeepError> {
        let mut recovery = batch::recover(
            self.bob_dir,
            RecoveryScope::Import { writing },
            &note_tasks::read_settings(self.bob_dir),
        )?;
        if let Some(child_env) = git {
            batch::reopen_uncommitted_losses(
                self.bob_dir,
                child_env,
                &mut recovery.store,
                self.notes,
            )?;
        }
        for stuck in recovery.stuck {
            outcome.failures.add(stuck.dest, stuck.notes, stuck.error);
        }
        let history = History::with_store(self.bob_dir, recovery.store)?;
        outcome.routes = Routes::read(self.bob_dir, self.notes);
        outcome.candidates = self.candidates(&history, &outcome.routes)?;

        // A picture is in the vault before the task that shows it. Dropping
        // this guard removes the ones no task shows in the end.
        let ready = to_write(&outcome.candidates, |standing| {
            *standing == Standing::HandOver
        });
        let mut saved = outcome.pictures.save(self.bob_dir, &ready);
        outcome.hold_for_pictures();
        let writer = BatchWriter::new(COMMAND, self.bob_dir, git);
        let minter = Minter::new(self.bob_dir);
        let mut batches = Vec::new();
        for (dest, planned) in outcome.by_destination() {
            let written =
                writer.write(&dest, &mut saved, |contents, indent| {
                    self.render(
                        outcome, &minter, &dest, &planned, contents, indent,
                    )
                });
            match written {
                Ok(batch) => batches.push(batch),
                Err(error) => {
                    let ids =
                        planned.into_iter().map(|planned| planned.note.id);
                    outcome.failures.add(dest, ids, error);
                }
            }
        }
        drop(saved);

        let count: usize =
            batches.iter().map(|batch| batch.written.len()).sum();
        let message = match count {
            0 => "bob gkeep sync: recover handed-over notes".to_string(),
            1 => "bob gkeep sync: hand 1 note to an agent".to_string(),
            _ => format!("bob gkeep sync: hand {count} notes to agents"),
        };
        let recovered = before.unfinished();
        outcome.commit = writer.commit(
            &message,
            &mut batches,
            |entry| {
                self.is_handoff(entry)
                    || entry.handoff.is_some()
                        && recovered.contains(entry.id.as_str())
            },
            &mut outcome.failures,
        )?;
        for batch in batches {
            outcome.written.extend(batch.written);
            outcome.unverified.extend(batch.unverified);
        }
        Ok(())
    }

    /// The tasks `planned` become in `dest`, whose contents are `contents`.
    fn render(
        &self,
        outcome: &Outcome,
        minter: &Minter,
        dest: &str,
        planned: &[PlannedNote],
        contents: &str,
        indent: &str,
    ) -> Result<Vec<WriteItem>, GkeepError> {
        let mut used = minter.used(dest, contents)?;
        let at = pull::current_ts();
        let items = planned.iter().map(|planned| {
            let route = outcome.routes.of(&planned.note.id);
            let note = route.task_note(&planned.note);
            let block_id = {
                let used = used.iter().map(String::as_str).collect();
                mint_block_id(&display_title(&note), &used)
            };
            used.insert(block_id.clone());
            let block = render_note(
                &note,
                indent,
                false,
                &outcome.pictures.views(&note),
            );
            WriteItem {
                note: planned.note.clone(),
                dest: dest.to_string(),
                markdown: block
                    .armed(&block_id)
                    .with_lead_rows(&route.lead_rows(indent)),
                attachments: outcome.pictures.receipt(&planned.note),
                handoff: Some(Handoff {
                    block_id,
                    machine: route
                        .machine()
                        .unwrap_or(self.machine)
                        .to_string(),
                    at: at.clone(),
                }),
            }
        });
        Ok(items.collect())
    }

    /// The titles that do not say how far their notes have got.
    fn title_edits(&self, outcome: &Outcome, journal: &Journal) -> Vec<Edit> {
        let mut titles = Titles::read(journal);
        outcome
            .candidates
            .iter()
            .filter_map(|candidate| {
                let wanted = self.wanted_mark(outcome, candidate);
                titles.edit(&candidate.planned.note, &wanted)
            })
            .collect()
    }

    /// The mark that says how far a note has got, as far as this run knows.
    fn wanted_mark(&self, outcome: &Outcome, candidate: &Candidate) -> Wanted {
        let note = &candidate.planned.note;
        // Everybody would see a mark on a shared note.
        if note.shared || outcome.failures.of(&note.id).is_some() {
            return Wanted::AsIs;
        }
        let queued = |handoff: &Handoff| {
            status_cache::parse_utc(&handoff.at).and_then(Mark::queued)
        };
        let mark = if let Some(item) = outcome.written_for(&note.id) {
            item.handoff.as_ref().and_then(queued)
        } else {
            match &candidate.standing {
                Standing::WithAgent(task) => match &task.progress {
                    Progress::Queued => queued(&task.handoff),
                    Progress::Launched(launch) => Mark::launched(
                        &launch.agent,
                        launch.elsewhere(),
                        launch.at,
                    ),
                    Progress::Refused { reason, .. } => Mark::refused(reason),
                    Progress::Withdrawn(_) => None,
                },
                Standing::Problem(problem) => Mark::problem(&problem.title),
                // Its tags work, or it has none any more.
                Standing::Waiting(Reason { code: "image", .. })
                | Standing::Held(Reason {
                    code: "not_tagged", ..
                }) => return Wanted::NoProblem,
                _ => None,
            }
        };
        mark.map_or(Wanted::AsIs, Wanted::Mark)
    }

    /// Make `edits` through `retitle`, and journal the ones that Keep took. A
    /// title that was changed meanwhile, or a note that is gone or shared by
    /// now, is left alone.
    fn update_titles(
        &self,
        outcome: &mut Outcome,
        edits: &[Edit],
        retitle: impl FnOnce(
            Vec<RetitleTarget>,
        ) -> Result<Vec<RetitleResult>, GkeepError>,
    ) -> Result<(), GkeepError> {
        let due: Vec<RetitleTarget> = edits
            .iter()
            .filter(|edit| edit.is_due())
            .map(Edit::target)
            .collect();
        let results = if due.is_empty() {
            Vec::new()
        } else {
            retitle(due)?
        };
        let status =
            |edit: &Edit| results.iter().find(|result| result.id == edit.id);
        let taken: Vec<&Edit> = edits
            .iter()
            .filter(|edit| {
                !edit.is_due()
                    || status(edit).is_some_and(|result| {
                        result.status == RetitleStatus::Retitled
                    })
            })
            .collect();
        batch::fail_if_injected("BOB_GKEEP_TEST_FAIL_AFTER_RETITLE", "")?;
        let ts = pull::current_ts();
        let records: Vec<JournalRecord> = taken
            .iter()
            .filter_map(|edit| {
                let candidate = outcome.candidate(&edit.id)?;
                let path = outcome.task_note(candidate).unwrap_or_default();
                Some(edit.record(&ts, &candidate.planned.note, path))
            })
            .collect();
        append_journal(&records);
        for edit in taken.into_iter().filter(|edit| edit.is_due()) {
            outcome.marked.insert(edit.id.clone(), edit.mark.clone());
        }
        let refused: Vec<&RetitleResult> = results
            .iter()
            .filter(|result| result.status == RetitleStatus::Error)
            .collect();
        let Some(first) = refused.first() else {
            return Ok(());
        };
        let detail = first.detail.as_deref().unwrap_or("no reason given");
        let titles = match refused.len() {
            1 => "1 title".to_string(),
            count => format!("{count} titles"),
        };
        Err(GkeepError::runtime(
            "retitle",
            format!("Keep did not take {titles}: {detail}"),
        )
        .with_hint("`gkeep.marks: off` in the config turns title marks off"))
    }
}

impl Outcome {
    /// The task this run wrote for a note, or would write.
    pub(super) fn written_for(&self, id: &str) -> Option<&WriteItem> {
        self.written.iter().find(|item| item.note.id == id)
    }

    fn candidate(&self, id: &str) -> Option<&Candidate> {
        self.candidates
            .iter()
            .find(|candidate| candidate.planned.note.id == id)
    }

    /// The vault note that has the task of `candidate`.
    fn task_note(&self, candidate: &Candidate) -> Option<String> {
        let id = &candidate.planned.note.id;
        match (self.written_for(id), &candidate.standing) {
            (Some(item), _) => Some(item.dest.clone()),
            (None, Standing::WithAgent(task)) => Some(task.note.clone()),
            (None, _) => None,
        }
    }

    /// The notes to file, by destination, oldest first within each. A note an
    /// earlier failure holds back is left out and recorded.
    fn by_destination(&mut self) -> BTreeMap<String, Vec<PlannedNote>> {
        let mut groups: BTreeMap<String, Vec<PlannedNote>> = BTreeMap::new();
        for candidate in &self.candidates {
            let id = &candidate.planned.note.id;
            if candidate.standing == Standing::HandOver
                && let Some(dest) = self.routes.of(id).destination()
                && !self.failures.holds(id, &dest)
            {
                groups
                    .entry(dest)
                    .or_default()
                    .push(candidate.planned.clone());
            }
        }
        groups
    }

    /// The vault-relative notes this run is about to write.
    fn destinations(&self) -> BTreeSet<String> {
        self.candidates
            .iter()
            .filter(|candidate| candidate.standing == Standing::HandOver)
            .filter_map(|candidate| {
                self.routes.of(&candidate.planned.note.id).destination()
            })
            .collect()
    }

    /// A note whose picture can still arrive waits for it.
    fn hold_for_pictures(&mut self) {
        for candidate in &mut self.candidates {
            if candidate.standing == Standing::HandOver
                && let Some(hold) = self.pictures.hold(&candidate.planned)
            {
                candidate.standing =
                    Standing::Waiting(Reason::new("image", hold.reason()));
            }
        }
    }
}

/// Finds free block IDs, archived tasks' included.
struct Minter<'a> {
    bob_dir: &'a Path,
    archives: Result<ArchivePairIndex, String>,
}

impl<'a> Minter<'a> {
    fn new(bob_dir: &'a Path) -> Self {
        Self {
            bob_dir,
            archives: ArchivePairIndex::read_vault(bob_dir)
                .map_err(|error| format!("read the done archives: {error}")),
        }
    }

    /// The block IDs that `dest`, with these contents, has no room for.
    fn used(
        &self,
        dest: &str,
        contents: &str,
    ) -> Result<HashSet<String>, GkeepError> {
        self.archives
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|archives| {
                collect_done::used_block_ids(
                    self.bob_dir,
                    &self.bob_dir.join(dest),
                    contents,
                    archives,
                )
            })
            .map(|used| used.into_iter().collect())
            .map_err(|error| GkeepError::runtime("vault", error))
    }
}

/// The candidates `wanted` picks, as the plan that pictures work from.
fn to_write(
    candidates: &[Candidate],
    wanted: impl Fn(&Standing) -> bool,
) -> Plan {
    let notes: Vec<PlannedNote> = candidates
        .iter()
        .filter(|candidate| wanted(&candidate.standing))
        .map(|candidate| candidate.planned.clone())
        .collect();
    Plan {
        summary: plan::PlanSummary {
            new: notes.len(),
            ..plan::PlanSummary::default()
        },
        notes,
    }
}

/// Journal the new tasks. The receipts are the real record.
fn journal(outcome: &Outcome) {
    let ts = pull::current_ts();
    let records: Vec<JournalRecord> = outcome
        .written
        .iter()
        .map(|item| {
            JournalRecord::of_note(
                &ts,
                JournalEvent::Written,
                &item.note,
                item.dest.clone(),
                outcome.commit.clone(),
            )
        })
        .collect();
    append_journal(&records);
}

/// The journal is this host's memory. Losing a line of it is no failure.
fn append_journal(records: &[JournalRecord]) {
    if records.is_empty() {
        return;
    }
    if let Err(error) = Journal::append(&pull::journal_path(), records) {
        ui::warn(&format!("append the gkeep journal: {error}"));
    }
}
