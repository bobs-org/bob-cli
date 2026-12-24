//! `bob gkeep sync`: hand tagged Keep notes to agents.
//!
//! A note with `#sase` and a `#+name` becomes one task with `#agent`, a block
//! ID, and its `sase` block, in the note its tags name. `bob agents` takes it
//! from there, as it does for any task Bryan writes. The note itself stays in
//! Keep.
//!
//! One note starts one agent, ever. The receipt that names the task is
//! prepared before the task is written, so whatever a crash leaves behind,
//! the next run finds the task instead of filing a second one. Only the
//! `agents.writer` host runs this, and never an agent.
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
    model::KeepNote,
    plan::{self, NoteState, Plan, PlanAction, PlanOptions, PlannedNote},
    pull,
    render::{display_title, render_note},
    route::{NoteRoute, Routes},
    status,
    status_cache::{self, StatusCache},
    sync_report,
    tags::{self, TagProblem, TagProblemKind},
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

/// A note is handed over once nobody has edited it for this long.
const QUIET: TimeDelta = TimeDelta::minutes(2);

/// How long Keep can be out of reach before a run fails.
const PATIENCE: TimeDelta = TimeDelta::minutes(15);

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
    /// An earlier run handed it over, to the task in `dest`.
    WithAgent { dest: String, handoff: Handoff },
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
    if let Some(skipped) = remembered_refusal(&config)? {
        return Ok(Finished::Skipped(skipped));
    }

    let show_progress = !args.format.is_json() && !args.quiet;
    let client = AdapterClient::resolve(&config)?;
    let started_at = ui::now_utc();
    let answer = config.read_token_unattended().and_then(|token| {
        let creds = Credentials::from_config(&config, &token);
        let notes = client.snapshot(
            &creds,
            false,
            show_progress.then_some("Reading Google Keep"),
        )?;
        Ok((creds, notes))
    });
    let (creds, notes) = match answer {
        Ok(answer) => answer,
        Err(error) => {
            StatusCache::record_failure(&config, &error, started_at);
            return out_of_reach(&config, error, started_at)
                .map(Finished::Skipped);
        }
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
    let candidates = run.candidates(&history, &routes);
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
        return Ok(Finished::Done(Box::new(outcome)));
    }

    outcome.hold_for_pictures();
    let writing = outcome.destinations();
    let child_env = ob::child_env();
    let git =
        pull::is_git_worktree(&bob_dir, &child_env)?.then_some(&child_env);
    if writing.is_empty()
        && history.unfinished().is_empty()
        && !run.owes_commit(&history.store, git)?
    {
        return Ok(Finished::Done(Box::new(outcome)));
    }
    let Some(vault) = wait_for_vault()? else {
        return Ok(Finished::Skipped(Skipped::busy("vault maintenance")));
    };
    run.write_vault(&mut outcome, &history, &writing, git)?;
    drop(vault);
    journal(&outcome);
    // Count again, now that the new tasks are in the vault.
    record_observation(&config, &notes, &bob_dir, started_at);
    Ok(Finished::Done(Box::new(outcome)))
}

/// This host's name, when it is the one that starts agents.
fn require_writer() -> Result<String, GkeepError> {
    let agents = bob_config::load_agents_config(&bob_config::config_path())
        .map_err(|error| GkeepError::setup("config", error.to_string()))?;
    if let WriterPin::Invalid(message) = &agents.writer {
        return Err(GkeepError::setup("config", message.clone()));
    }
    writer_pin::check_writer("agents.writer", agents.writer.host()).map_err(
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
/// a refused sign-in only gets worse with every try.
fn remembered_refusal(
    config: &GkeepConfig,
) -> Result<Option<Skipped>, GkeepError> {
    let Some(failure) = StatusCache::load(config).failure else {
        return Ok(None);
    };
    match failure.state.as_str() {
        "auth" => Err(GkeepError::runtime("auth", failure.message)
            .with_hint(failure.hint.as_deref().unwrap_or(LOGIN_HINT))),
        "rate_limited" => Ok(status::backoff_end(&failure)
            .filter(|end| *end > ui::now_utc())
            .map(rate_limited)),
        _ => Ok(None),
    }
}

const LOGIN_HINT: &str = "run `bob gkeep login`";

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
    let recent = failure
        .and_then(|failure| status_cache::parse_utc(&failure.since))
        .is_some_and(|since| now - since < PATIENCE);
    if !recent {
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
    if let Some(observation) =
        status_cache::observe_default(notes, bob_dir, started_at, COMMAND)
    {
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
    fn candidates(&self, history: &History, routes: &Routes) -> Vec<Candidate> {
        let options = PlanOptions {
            ids: self.args.id.clone(),
            ..PlanOptions::default()
        };
        plan::classify_with_imports(
            self.notes,
            &history.ledger,
            &history.journal,
            &history.store,
            &options,
        )
        .notes
        .into_iter()
        .filter_map(|mut planned| {
            let route = routes.of(&planned.note.id);
            let standing = self.standing(&planned.note, route, history)?;
            // A sync has its own idea of what is new.
            if matches!(standing, Standing::HandOver | Standing::Unsettled) {
                planned.state = NoteState::New;
                planned.action = PlanAction::Write;
                planned.skip_reason = None;
            }
            Some(Candidate { planned, standing })
        })
        .collect()
    }

    /// Where `note` stands, or `None` when it does not ask for an agent.
    fn standing(
        &self,
        note: &KeepNote,
        route: &NoteRoute,
        history: &History,
    ) -> Option<Standing> {
        let held =
            |code, text: &str| Some(Standing::Held(Reason::new(code, text)));
        let agent = tags::read(note).agent();
        if !agent || matches!(route, NoteRoute::Plain { .. }) {
            // Only a note named with `-i` needs to hear why nothing happens.
            let missing = if agent {
                "#sase needs #+project"
            } else {
                "no #sase tag"
            };
            return (!self.args.id.is_empty())
                .then(|| held("not_tagged", missing))
                .flatten();
        }
        if let Some((entry, handoff)) =
            imports::handoff_of(&history.store, &note.id)
        {
            return Some(Standing::WithAgent {
                dest: entry.path.clone(),
                handoff: handoff.clone(),
            });
        }
        if note.shared {
            return held("shared", "shared notes never start an agent");
        }
        if note.pinned {
            return held("pinned", "pinned");
        }
        if note.archived {
            return held("archived", "archived");
        }
        if is_marked(note) {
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
        // A half-typed tag is not a problem yet, so this comes first.
        let quiet = status_cache::parse_utc(&note.edited)
            .is_some_and(|edited| self.started_at - edited >= QUIET);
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
        Some(match route {
            NoteRoute::Problem(problem) => Standing::Problem(problem.clone()),
            NoteRoute::Plain { .. } | NoteRoute::To(_) => Standing::HandOver,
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
        outcome.candidates = self.candidates(&history, &outcome.routes);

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
}

impl Outcome {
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

/// Whether the title starts the way Bob marks a note that has a task. Without
/// a receipt it is a copy, or the vault has not caught up.
fn is_marked(note: &KeepNote) -> bool {
    let title = display_title(note);
    ["⏳ Queued ", "🤖 "]
        .iter()
        .any(|mark| title.starts_with(mark))
}

/// Journal the new tasks. The receipts are the real record.
fn journal(outcome: &Outcome) {
    if outcome.written.is_empty() {
        return;
    }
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
    if let Err(error) = Journal::append(&pull::journal_path(), &records) {
        ui::warn(&format!("append the gkeep journal: {error}"));
    }
}
