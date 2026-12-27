//! Host-local Keep status cache: the default-pull observation that
//! `bob gkeep status` will serve.
//!
//! Lives at `bob_cli_state_dir()/gkeep/status.json` (directory `0700`,
//! file `0600`). Recording is best-effort: a failed write warns on
//! stderr and never changes a command's exit code or stdout.

use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    adapter::Credentials,
    config::GkeepConfig,
    ledger::{Journal, Ledger},
    model::KeepNote,
    plan::{load_gkeep_routing, NoteState, Plan, PlanAction, PlanOptions},
    stage::Reading,
    ui, GkeepError,
};
use crate::native::env as bob_env;

const CACHE_VERSION: u32 = 1;

/// The kind of a sign-in that failed for no reason Google gave. Unlike
/// `auth`, it may pass by itself.
pub(super) const SIGN_IN: &str = "signin";

const STATUS_LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const STATUS_LOCK_POLL: Duration = Duration::from_millis(10);

/// Namespace for the persisted Keep status cache.
pub(super) struct StatusCache;

/// Persisted cache document (`cache_version: 1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct CacheDoc {
    pub(super) cache_version: u32,
    pub(super) config_key: String,
    pub(super) verified: bool,
    pub(super) observation: Option<Observation>,
    pub(super) invalidated_at: Option<String>,
    pub(super) failure: Option<Failure>,
    pub(super) last_contact_at: Option<String>,
    pub(super) budget: Option<Budget>,
    /// When the last good `bob gkeep sync` on this host started.
    #[serde(default)]
    pub(super) last_sync_at: Option<String>,
}

/// One default-pull observation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Observation {
    pub(super) started_at: String,
    pub(super) source: String,
    pub(super) pull: PullCounts,
    pub(super) stays: StayCounts,
    #[serde(default)]
    pub(super) agents: AgentCounts,
}

/// Notes for agents, which `pull` never counts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub(super) struct AgentCounts {
    /// Tagged, and not handed over yet.
    pub(super) waiting: usize,
    /// Handed over, and no agent has started.
    pub(super) queued: usize,
    /// An agent started.
    pub(super) launched: usize,
    /// No agent comes for it the way it is.
    pub(super) problem: usize,
}

/// Actionable Keep counts: a partition of `total`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub(super) struct PullCounts {
    pub(super) total: usize,
    pub(super) new: usize,
    pub(super) links: usize,
    pub(super) revised: usize,
    pub(super) pending: usize,
}

/// Notes a default pull leaves in Keep.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub(super) struct StayCounts {
    pub(super) pinned: usize,
    pub(super) shared: usize,
    pub(super) empty: usize,
}

/// The last recorded adapter failure.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Failure {
    pub(super) state: String,
    pub(super) kind: String,
    pub(super) message: String,
    pub(super) hint: Option<String>,
    pub(super) since: String,
    pub(super) last_at: String,
    /// When the failure was recorded: the end of the run that met it, where
    /// `last_at` is its start.
    #[serde(default)]
    pub(super) recorded_at: Option<String>,
    pub(super) count: u32,
    /// The [`fingerprint`] of the token that Google refused, for `auth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) refused_token: Option<String>,
}

impl Failure {
    /// Whether Google refused exactly this token. A record without a
    /// fingerprint cannot tell, so its token gets one more try.
    pub(super) fn refused(&self, token: &str) -> bool {
        self.refused_token.as_deref() == Some(&*fingerprint(token))
    }

    /// Whether `other` is more of the same trouble. A sign-in that Google did
    /// not explain is an `error` too, but it has a patience of its own.
    fn continues(&self, other: &Self) -> bool {
        self.state == other.state
            && (self.kind == SIGN_IN) == (other.kind == SIGN_IN)
    }
}

/// Automatic-check budget for the next phase.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Budget {
    pub(super) day: String,
    pub(super) used: u32,
}

impl StatusCache {
    /// Load the cache for `config`. Missing, corrupt, version-mismatched,
    /// or different-key files load as empty.
    ///
    /// Lock-free and side-effect-free: writers replace the file with an
    /// atomic rename, so a reader sees the old or the new document.
    pub(super) fn load(config: &GkeepConfig) -> CacheDoc {
        load_doc(&status_dir(), config)
    }

    /// Note a status-initiated Keep contact at `now`: arms the 60 s
    /// floor and, for an automatic (not forced) check, counts one
    /// against the local day's budget.
    pub(super) fn begin_check(
        config: &GkeepConfig,
        now: DateTime<Utc>,
        day: &str,
        forced: bool,
    ) {
        warn_write(begin_check_at(&status_dir(), config, now, day, forced));
    }

    /// Record a successful default-pull observation.
    pub(super) fn record_observation(
        config: &GkeepConfig,
        observation: Observation,
    ) {
        warn_write(record_observation_at(&status_dir(), config, observation));
    }

    /// Record an adapter failure. Setup errors and unmapped kinds are
    /// ignored. `sent` is what the failed request signed in with, if it got
    /// that far.
    pub(super) fn record_failure(
        config: &GkeepConfig,
        error: &GkeepError,
        sent: Option<&Credentials>,
        started_at: DateTime<Utc>,
    ) {
        let Some(state) = failure_state(error.kind()) else {
            return;
        };
        warn_write(record_failure_at(
            &status_dir(),
            config,
            error,
            state,
            sent.map(Credentials::master_token),
            started_at,
            ui::now_utc(),
        ));
    }

    /// Remember that a whole sync went well.
    pub(super) fn record_sync(config: &GkeepConfig, at: DateTime<Utc>) {
        warn_write(record_sync_at(&status_dir(), config, at));
    }

    /// Mark the cached count stale without clearing it.
    pub(super) fn invalidate(config: &GkeepConfig, at: DateTime<Utc>) {
        warn_write(invalidate_at(&status_dir(), config, at));
    }
}

impl Observation {
    /// Count a classified plan the way a default pull would act.
    ///
    /// `new` excludes `CreateRef` notes (those are `links`). Archived
    /// notes never count.
    pub(super) fn from_default_plan(
        plan: &Plan,
        started_at: DateTime<Utc>,
        source: &str,
    ) -> Self {
        let mut new = 0;
        let mut links = 0;
        let mut revised = 0;
        let mut pending = 0;
        let mut pinned = 0;
        let mut shared = 0;
        let mut empty = 0;
        let mut agents = AgentCounts::default();
        for planned in &plan.notes {
            if matches!(planned.action, PlanAction::CreateRef) {
                links += 1;
                continue;
            }
            match planned.state {
                NoteState::New => new += 1,
                NoteState::Revised => revised += 1,
                NoteState::Pending => pending += 1,
                NoteState::Pinned => pinned += 1,
                NoteState::Shared => shared += 1,
                NoteState::Empty => empty += 1,
                NoteState::Waiting => agents.waiting += 1,
                NoteState::Queued => agents.queued += 1,
                NoteState::Launched => agents.launched += 1,
                NoteState::Refused
                | NoteState::Withdrawn
                | NoteState::Problem
                | NoteState::Held => agents.problem += 1,
                NoteState::Archived => {}
            }
        }
        Self {
            started_at: fmt_utc(started_at),
            source: source.to_string(),
            pull: PullCounts {
                total: new + links + revised + pending,
                new,
                links,
                revised,
                pending,
            },
            stays: StayCounts {
                pinned,
                shared,
                empty,
            },
            agents,
        }
    }
}

/// Count what a default pull would do, for the cache.
pub(super) fn observe_default(
    config: &GkeepConfig,
    notes: &[KeepNote],
    bob_dir: &Path,
    started_at: DateTime<Utc>,
    source: &str,
) -> Option<Observation> {
    let plan = default_plan(config, notes, bob_dir)?;
    Some(Observation::from_default_plan(&plan, started_at, source))
}

/// Scan the vault the way `list` does (no warnings) and classify with
/// default options plus default gkeep URL routing.
pub(super) fn default_plan(
    config: &GkeepConfig,
    notes: &[KeepNote],
    bob_dir: &Path,
) -> Option<Plan> {
    let ledger = Ledger::scan(bob_dir).ok()?;
    let store_files = super::imports::read_all(bob_dir).ok()?;
    let journal_path = bob_env::bob_cli_state_dir()
        .join("gkeep")
        .join("journal.jsonl");
    let journal = Journal::read(&journal_path).ok()?;
    let routing = load_gkeep_routing(false).unwrap_or(None);
    let options = PlanOptions {
        routing,
        sync: config.sync(),
        ..PlanOptions::default()
    };
    Reading::of(bob_dir, notes, &ledger, &journal, &store_files, &options)
        .ok()
        .map(|reading| reading.plan)
}

pub(super) fn status_dir() -> PathBuf {
    bob_env::bob_cli_state_dir().join("gkeep")
}

fn config_key(config: &GkeepConfig) -> String {
    let mut hasher = Sha256::new();
    hasher.update(config.email().as_bytes());
    hasher.update([0u8]);
    hasher.update(config.device_id().as_bytes());
    hasher.update([0u8]);
    hasher.update(config.token_command().as_bytes());
    hasher.update([0u8]);
    hasher.update(config.target().as_bytes());
    hex::encode(hasher.finalize())
}

/// A short name for a token that says nothing about the token itself.
fn fingerprint(token: &str) -> String {
    let mut digest = hex::encode(Sha256::digest(token.as_bytes()));
    digest.truncate(12);
    digest
}

pub(super) fn fmt_utc(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub(super) fn parse_utc(stamp: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(stamp)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn stamp_ge(left: &str, right: &str) -> bool {
    match (parse_utc(left), parse_utc(right)) {
        (Some(left), Some(right)) => left >= right,
        _ => true,
    }
}

fn failure_state(kind: &str) -> Option<&'static str> {
    match kind {
        "network" | "timeout" => Some("offline"),
        "rate_limit" => Some("rate_limited"),
        "auth" => Some("auth"),
        "locked" => Some("locked"),
        SIGN_IN | "adapter" | "protocol" | "internal" | "dependency" => {
            Some("error")
        }
        _ => None,
    }
}

fn one_line(message: &str) -> String {
    message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Keep check failed")
        .to_string()
}

fn empty_doc(config: &GkeepConfig) -> CacheDoc {
    CacheDoc {
        cache_version: CACHE_VERSION,
        config_key: config_key(config),
        verified: false,
        observation: None,
        invalidated_at: None,
        failure: None,
        last_contact_at: None,
        budget: None,
        last_sync_at: None,
    }
}

fn load_doc(dir: &Path, config: &GkeepConfig) -> CacheDoc {
    let path = dir.join("status.json");
    let Ok(text) = fs::read_to_string(path) else {
        return empty_doc(config);
    };
    let Ok(doc) = serde_json::from_str::<CacheDoc>(&text) else {
        return empty_doc(config);
    };
    if doc.cache_version != CACHE_VERSION
        || doc.config_key != config_key(config)
    {
        return empty_doc(config);
    }
    doc
}

fn apply_observation(doc: &mut CacheDoc, observation: Observation) -> bool {
    if let Some(current) = &doc.observation
        && !stamp_ge(&observation.started_at, &current.started_at)
    {
        return false;
    }
    if let Some(invalidated) = &doc.invalidated_at
        && !stamp_ge(&observation.started_at, invalidated)
    {
        return false;
    }
    doc.verified = true;
    doc.observation = Some(observation);
    doc.failure = None;
    doc.invalidated_at = None;
    true
}

fn apply_failure(
    doc: &mut CacheDoc,
    failure: Failure,
    started_at: &str,
) -> bool {
    if let Some(current) = &doc.observation
        && !stamp_ge(started_at, &current.started_at)
    {
        return false;
    }
    match &mut doc.failure {
        Some(existing) if existing.continues(&failure) => {
            // Runs side by side meet the same trouble. Only one that began
            // after the last failure shows that it goes on.
            let side_by_side = existing
                .recorded_at
                .as_deref()
                .is_some_and(|recorded| !stamp_ge(started_at, recorded));
            if !side_by_side {
                existing.count = existing.count.saturating_add(1);
            }
            if stamp_ge(&failure.last_at, &existing.last_at) {
                existing.last_at = failure.last_at;
            }
            existing.recorded_at = failure.recorded_at;
            existing.message = failure.message;
            existing.hint = failure.hint;
            existing.kind = failure.kind;
            existing.refused_token = failure.refused_token;
        }
        _ => {
            doc.failure = Some(failure);
        }
    }
    true
}

fn write_doc(dir: &Path, doc: &CacheDoc) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        let _ = builder.create(dir);
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    let path = dir.join("status.json");
    let temp = dir.join(format!("status.json.tmp{}", std::process::id()));
    let mut text =
        serde_json::to_string_pretty(doc).map_err(io::Error::other)?;
    text.push('\n');
    fs::write(&temp, &text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temp, &path).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

fn with_lock<T>(
    dir: &Path,
    op: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let file = bob_env::create_state_lock_file(dir, "status.lock")?;
    lock_exclusive(&file, STATUS_LOCK_TIMEOUT)?;
    op()
}

fn lock_exclusive(file: &fs::File, timeout: Duration) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if start.elapsed() >= timeout {
                    return Err(error);
                }
                thread::sleep(STATUS_LOCK_POLL);
            }
            Err(error) => return Err(error),
        }
    }
}

fn warn_write(result: io::Result<()>) {
    if let Err(error) = result {
        ui::warn(&format!("could not update Keep status cache: {error}"));
    }
}

fn record_observation_at(
    dir: &Path,
    config: &GkeepConfig,
    observation: Observation,
) -> io::Result<()> {
    with_lock(dir, || {
        let mut doc = load_doc(dir, config);
        if apply_observation(&mut doc, observation) {
            write_doc(dir, &doc)?;
        }
        Ok(())
    })
}

fn record_failure_at(
    dir: &Path,
    config: &GkeepConfig,
    error: &GkeepError,
    state: &str,
    token: Option<&str>,
    started_at: DateTime<Utc>,
    recorded_at: DateTime<Utc>,
) -> io::Result<()> {
    let stamp = fmt_utc(started_at);
    let failure = Failure {
        state: state.to_string(),
        kind: error.kind().to_string(),
        message: one_line(error.message()),
        hint: error.hint().map(str::to_string),
        since: stamp.clone(),
        last_at: stamp.clone(),
        recorded_at: Some(fmt_utc(recorded_at)),
        count: 1,
        refused_token: token.filter(|_| state == "auth").map(fingerprint),
    };
    with_lock(dir, || {
        let mut doc = load_doc(dir, config);
        if apply_failure(&mut doc, failure, &stamp) {
            write_doc(dir, &doc)?;
        }
        Ok(())
    })
}

fn begin_check_at(
    dir: &Path,
    config: &GkeepConfig,
    now: DateTime<Utc>,
    day: &str,
    forced: bool,
) -> io::Result<()> {
    with_lock(dir, || {
        let mut doc = load_doc(dir, config);
        doc.last_contact_at = Some(fmt_utc(now));
        if !forced {
            match &mut doc.budget {
                Some(budget) if budget.day == day => {
                    budget.used = budget.used.saturating_add(1);
                }
                _ => {
                    doc.budget = Some(Budget {
                        day: day.to_string(),
                        used: 1,
                    });
                }
            }
        }
        write_doc(dir, &doc)
    })
}

fn record_sync_at(
    dir: &Path,
    config: &GkeepConfig,
    at: DateTime<Utc>,
) -> io::Result<()> {
    with_lock(dir, || {
        let mut doc = load_doc(dir, config);
        doc.last_sync_at = Some(fmt_utc(at));
        write_doc(dir, &doc)
    })
}

fn invalidate_at(
    dir: &Path,
    config: &GkeepConfig,
    at: DateTime<Utc>,
) -> io::Result<()> {
    with_lock(dir, || {
        let mut doc = load_doc(dir, config);
        doc.invalidated_at = Some(fmt_utc(at));
        write_doc(dir, &doc)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::gkeep::model::{KeepContent, KeepNoteKind};
    use crate::native::gkeep::plan::{Plan, PlanSummary, PlannedNote};

    fn config() -> GkeepConfig {
        GkeepConfig::for_tests("bryan@example.com", "abc123", 30)
    }

    fn other_config() -> GkeepConfig {
        GkeepConfig::for_tests("other@example.com", "abc123", 30)
    }

    fn ts(stamp: &str) -> DateTime<Utc> {
        parse_utc(stamp).expect("test timestamp")
    }

    fn sample_observation(started_at: &str, new: usize) -> Observation {
        Observation {
            started_at: started_at.to_string(),
            source: "list".to_string(),
            pull: PullCounts {
                total: new,
                new,
                links: 0,
                revised: 0,
                pending: 0,
            },
            stays: StayCounts::default(),
            agents: AgentCounts::default(),
        }
    }

    fn sample_note(id: &str) -> KeepNote {
        KeepNote {
            id: id.to_string(),
            server_id: None,
            kind: KeepNoteKind::Note,
            content: KeepContent {
                title: "Call the bank".to_string(),
                text: String::new(),
                items: Vec::new(),
            },
            pinned: false,
            archived: false,
            shared: false,
            labels: Vec::new(),
            attachments: Vec::new(),
            links: Vec::new(),
            created: "2026-10-31T12:00:00Z".to_string(),
            edited: "2026-10-31T12:00:00Z".to_string(),
            updated: None,
            url: None,
            marked: None,
        }
    }

    fn planned(
        note: KeepNote,
        state: NoteState,
        action: PlanAction,
    ) -> PlannedNote {
        PlannedNote {
            ref_: "abcd123".to_string(),
            note,
            state,
            action,
            skip_reason: None,
            ref_intent: None,
            ref_route: None,
            titled_video_candidate: false,
        }
    }

    #[test]
    fn file_mode_is_0600() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T14:00:00Z", 1),
        )
        .expect("write");
        let path = dir.path().join("status.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path)
                .expect("stat status.json")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = path;
    }

    #[test]
    fn corrupt_and_mismatched_key_load_empty() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        fs::write(dir.path().join("status.json"), "{not json").expect("write");
        let loaded = load_doc(dir.path(), &config);
        assert!(!loaded.verified);
        assert!(loaded.observation.is_none());

        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T14:00:00Z", 2),
        )
        .expect("write");
        let mismatched = load_doc(dir.path(), &other_config());
        assert!(mismatched.observation.is_none());
        assert_eq!(mismatched.config_key, config_key(&other_config()));
    }

    #[test]
    fn newest_observation_wins() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T14:00:00Z", 1),
        )
        .expect("first");
        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T14:01:00Z", 3),
        )
        .expect("second");
        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T13:59:00Z", 9),
        )
        .expect("older ignored");
        let loaded = load_doc(dir.path(), &config);
        let observation = loaded.observation.expect("observation");
        assert_eq!(observation.pull.new, 3);
        assert_eq!(observation.started_at, "2026-10-31T14:01:00Z");
        assert!(loaded.verified);
    }

    #[test]
    fn older_failure_is_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T14:00:00Z", 1),
        )
        .expect("observation");
        let error = GkeepError::runtime("network", "down".to_string());
        record_failure_at(
            dir.path(),
            &config,
            &error,
            "offline",
            None,
            ts("2026-10-31T13:59:00Z"),
            ts("2026-10-31T13:59:00Z"),
        )
        .expect("older failure");
        let loaded = load_doc(dir.path(), &config);
        assert!(loaded.failure.is_none());
        assert!(loaded.verified);

        record_failure_at(
            dir.path(),
            &config,
            &error,
            "offline",
            None,
            ts("2026-10-31T14:00:00Z"),
            ts("2026-10-31T14:00:00Z"),
        )
        .expect("same-time failure");
        let loaded = load_doc(dir.path(), &config);
        let failure = loaded.failure.expect("failure");
        assert_eq!(failure.state, "offline");
        assert_eq!(failure.count, 1);
        assert!(loaded.observation.is_some());
    }

    #[test]
    fn invalidation_drops_older_observations() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T14:00:00Z", 1),
        )
        .expect("observation");
        invalidate_at(dir.path(), &config, ts("2026-10-31T14:05:00Z"))
            .expect("invalidate");
        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T14:04:00Z", 0),
        )
        .expect("older after invalidate");
        let loaded = load_doc(dir.path(), &config);
        assert_eq!(
            loaded.invalidated_at.as_deref(),
            Some("2026-10-31T14:05:00Z")
        );
        assert_eq!(
            loaded.observation.as_ref().map(|obs| obs.pull.new),
            Some(1)
        );

        record_observation_at(
            dir.path(),
            &config,
            sample_observation("2026-10-31T14:05:00Z", 4),
        )
        .expect("new enough");
        let loaded = load_doc(dir.path(), &config);
        assert!(loaded.invalidated_at.is_none());
        assert_eq!(loaded.observation.expect("obs").pull.new, 4);
    }

    #[test]
    fn setup_errors_are_not_mapped() {
        assert_eq!(failure_state("config"), None);
        assert_eq!(failure_state("token"), None);
        assert_eq!(failure_state("uv"), None);
        assert_eq!(failure_state("network"), Some("offline"));
        assert_eq!(failure_state("timeout"), Some("offline"));
        assert_eq!(failure_state("rate_limit"), Some("rate_limited"));
        assert_eq!(failure_state("auth"), Some("auth"));
        assert_eq!(failure_state("locked"), Some("locked"));
        assert_eq!(failure_state("adapter"), Some("error"));
        assert_eq!(failure_state("signin"), Some("error"));
    }

    #[test]
    fn from_default_plan_splits_create_ref_into_links() {
        let notes = vec![
            planned(sample_note("n1"), NoteState::New, PlanAction::Write),
            planned(sample_note("n2"), NoteState::New, PlanAction::CreateRef),
            planned(
                sample_note("n3"),
                NoteState::Pending,
                PlanAction::ArchiveOnly,
            ),
            planned(sample_note("n4"), NoteState::Pinned, PlanAction::Skip),
        ];
        let plan = Plan {
            notes,
            summary: PlanSummary::default(),
        };
        let observation = Observation::from_default_plan(
            &plan,
            ts("2026-10-31T14:00:00Z"),
            "list",
        );
        assert_eq!(observation.pull.new, 1);
        assert_eq!(observation.pull.links, 1);
        assert_eq!(observation.pull.pending, 1);
        assert_eq!(observation.pull.total, 3);
        assert_eq!(observation.stays.pinned, 1);
        assert_eq!(observation.source, "list");
    }

    #[test]
    fn notes_for_agents_are_counted_apart() {
        let states = [
            (NoteState::Waiting, PlanAction::Leave),
            (NoteState::Queued, PlanAction::Leave),
            (NoteState::Launched, PlanAction::ArchiveOnly),
            (NoteState::Launched, PlanAction::WriteRevision),
            (NoteState::Refused, PlanAction::ArchiveOnly),
            (NoteState::Withdrawn, PlanAction::ArchiveOnly),
            (NoteState::Problem, PlanAction::Leave),
            (NoteState::Held, PlanAction::Leave),
        ];
        let plan = Plan {
            notes: states
                .into_iter()
                .map(|(state, action)| planned(sample_note("n"), state, action))
                .collect(),
            summary: PlanSummary::default(),
        };
        let observation = Observation::from_default_plan(
            &plan,
            ts("2026-10-31T10:00:00Z"),
            "pull",
        );
        assert_eq!(observation.pull, PullCounts::default());
        assert_eq!(observation.stays, StayCounts::default());
        assert_eq!(
            observation.agents,
            AgentCounts {
                waiting: 1,
                queued: 1,
                launched: 2,
                problem: 4,
            }
        );
    }

    #[test]
    fn a_cache_from_before_agents_still_loads() {
        let dir = tempfile::tempdir().expect("temp dir");
        let stamp = "2026-10-31T10:00:00Z";
        record_observation_at(
            dir.path(),
            &config(),
            sample_observation(stamp, 2),
        )
        .expect("record");
        let path = dir.path().join("status.json");
        let mut old: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("read"))
                .expect("a document");
        old.as_object_mut().expect("object").remove("last_sync_at");
        old["observation"]
            .as_object_mut()
            .expect("object")
            .remove("agents");
        fs::write(&path, old.to_string()).expect("write");
        assert_eq!(
            load_doc(dir.path(), &config()).observation,
            Some(sample_observation(stamp, 2))
        );

        record_sync_at(dir.path(), &config(), ts("2026-10-31T11:00:00Z"))
            .expect("record a sync");
        let doc = load_doc(dir.path(), &config());
        assert_eq!(doc.last_sync_at.as_deref(), Some("2026-10-31T11:00:00Z"));
        assert!(doc.observation.is_some());
    }

    #[test]
    fn begin_check_arms_floor_and_counts_automatic_budget() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        begin_check_at(
            dir.path(),
            &config,
            ts("2026-10-31T14:00:00Z"),
            "2026-10-31",
            false,
        )
        .expect("automatic");
        begin_check_at(
            dir.path(),
            &config,
            ts("2026-10-31T14:10:00Z"),
            "2026-10-31",
            true,
        )
        .expect("forced");
        let loaded = load_doc(dir.path(), &config);
        assert_eq!(
            loaded.last_contact_at.as_deref(),
            Some("2026-10-31T14:10:00Z")
        );
        let budget = loaded.budget.expect("budget");
        assert_eq!((budget.day.as_str(), budget.used), ("2026-10-31", 1));

        begin_check_at(
            dir.path(),
            &config,
            ts("2026-11-01T09:00:00Z"),
            "2026-11-01",
            false,
        )
        .expect("next day");
        let budget = load_doc(dir.path(), &config).budget.expect("budget");
        assert_eq!((budget.day.as_str(), budget.used), ("2026-11-01", 1));
    }

    #[test]
    fn same_state_failure_increments_count() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        let error = GkeepError::runtime("network", "down".to_string());
        record_failure_at(
            dir.path(),
            &config,
            &error,
            "offline",
            None,
            ts("2026-10-31T14:00:00Z"),
            ts("2026-10-31T14:00:00Z"),
        )
        .expect("first");
        record_failure_at(
            dir.path(),
            &config,
            &error,
            "offline",
            None,
            ts("2026-10-31T14:01:00Z"),
            ts("2026-10-31T14:01:00Z"),
        )
        .expect("second");
        let loaded = load_doc(dir.path(), &config);
        let failure = loaded.failure.expect("failure");
        assert_eq!(failure.count, 2);
        assert_eq!(failure.since, "2026-10-31T14:00:00Z");
        assert_eq!(failure.last_at, "2026-10-31T14:01:00Z");
    }

    #[test]
    fn runs_side_by_side_count_as_one_failure() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        let fail = |started: &str, recorded: &str| {
            record_failure_at(
                dir.path(),
                &config,
                &GkeepError::runtime("rate_limit", "slow down".to_string()),
                "rate_limited",
                None,
                ts(started),
                ts(recorded),
            )
            .expect("record");
            let failure = load_doc(dir.path(), &config).failure;
            let failure = failure.expect("failure");
            (failure.count, failure.last_at)
        };
        // A cron run, and one by hand that began before the first one ended.
        fail("2026-12-24T14:40:02Z", "2026-12-24T14:40:52Z");
        assert_eq!(
            fail("2026-12-24T14:40:14Z", "2026-12-24T14:40:58Z"),
            (1, "2026-12-24T14:40:14Z".to_string())
        );
        // The longest of three runs reports last. The wait does not shrink.
        assert_eq!(
            fail("2026-12-24T14:40:03Z", "2026-12-24T14:41:30Z"),
            (1, "2026-12-24T14:40:14Z".to_string())
        );
        // The next run met the limit after all of that.
        assert_eq!(
            fail("2026-12-24T15:45:00Z", "2026-12-24T15:45:20Z"),
            (2, "2026-12-24T15:45:00Z".to_string())
        );
    }

    #[test]
    fn an_unfinished_sign_in_has_a_count_and_a_start_of_its_own() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        let fail = |kind: &str, at: &str| {
            record_failure_at(
                dir.path(),
                &config,
                &GkeepError::runtime(kind, "it broke".to_string()),
                failure_state(kind).expect("a state"),
                Some("aas_et/a-token"),
                ts(at),
                ts(at),
            )
            .expect("record");
            let failure = load_doc(dir.path(), &config).failure;
            let failure = failure.expect("failure");
            assert_eq!(failure.state, "error", "{kind}");
            assert_eq!(failure.refused_token, None, "{kind}");
            (failure.count, failure.since)
        };
        let first = "2026-10-31T09:00:00Z";
        assert_eq!(fail("internal", first), (1, first.to_string()));
        // Two kinds of other trouble still count together.
        let at = "2026-10-31T10:00:00Z";
        assert_eq!(fail("adapter", at), (2, first.to_string()));
        let sign_in = "2026-10-31T11:00:00Z";
        assert_eq!(fail(SIGN_IN, sign_in), (1, sign_in.to_string()));
        let at = "2026-10-31T11:40:00Z";
        assert_eq!(fail(SIGN_IN, at), (2, sign_in.to_string()));
        let last = "2026-10-31T13:00:00Z";
        assert_eq!(fail("internal", last), (1, last.to_string()));
    }

    #[test]
    fn a_refused_token_is_known_by_its_fingerprint() {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = config();
        let refuse = |token: Option<&str>, at: &str| {
            record_failure_at(
                dir.path(),
                &config,
                &GkeepError::runtime("auth", "BadAuthentication".to_string()),
                "auth",
                token,
                ts(at),
                ts(at),
            )
            .expect("record");
            let failure = load_doc(dir.path(), &config).failure;
            failure.expect("failure")
        };
        // A cookie in the store never got as far as Google.
        let failure = refuse(None, "2026-10-31T14:00:00Z");
        assert_eq!(failure.refused_token, None);
        assert!(!failure.refused("aas_et/old"));
        let failure = refuse(Some("aas_et/old"), "2026-10-31T14:05:00Z");
        assert!(failure.refused("aas_et/old"));
        assert!(!failure.refused("aas_et/new"));
        // The state stays, and the token in it is the last one tried.
        let failure = refuse(Some("aas_et/new"), "2026-10-31T14:10:00Z");
        assert_eq!(failure.count, 3);
        assert!(failure.refused("aas_et/new"));
        assert!(!failure.refused("aas_et/old"));
        let text = fs::read_to_string(dir.path().join("status.json"))
            .expect("read the cache");
        assert!(!text.contains("aas_et/"), "{text}");
    }

    #[test]
    fn a_failure_from_before_recorded_at_still_counts() {
        let old = r#"{"state":"offline","kind":"network","message":"down",
            "hint":null,"since":"2026-10-31T14:00:00Z",
            "last_at":"2026-10-31T14:00:00Z","count":1}"#;
        let old: Failure = serde_json::from_str(old).expect("an old failure");
        let mut doc = empty_doc(&config());
        doc.failure = Some(old.clone());
        let next = Failure {
            last_at: "2026-10-31T14:00:30Z".to_string(),
            ..old
        };
        assert!(apply_failure(&mut doc, next, "2026-10-31T14:00:30Z"));
        assert_eq!(doc.failure.expect("failure").count, 2);
    }
}
