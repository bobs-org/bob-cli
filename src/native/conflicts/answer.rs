//! Answering conflicts, and taking the last answer back.
//!
//! An answer lands in one local commit with everything it needs: the notes it
//! changes, one `answered` event per change, and an `applied` event that can
//! turn the notes back byte for byte. Vault sync publishes that commit later.
//! Either all of a selection is answered or none of it.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
};

use chrono::SecondsFormat;
use serde::Serialize;

use super::{
    apply::{self, Effect},
    note_name,
    report::{self, Item, Kind, Row, DELETE, DISMISS, KEEP, RESTORE, RETRY},
    survey, Change, Evidence, Ledger, Survey,
};
use crate::native::{
    agent_signature::{agent_present, resolve_agent_for_records},
    agents::store::lock_vault_for,
    conflict_journal::{self, Applied, ChangeRecord, Reply, Splice, Written},
    note_queue::{reading, Queue},
    ob::{self, ChildEnv},
    pref_journal::{self, CONFLICTS},
    vault_block_merge::{self, MergeInput, MergeOutcome, MergePolicy, Side},
    vault_clobber,
    vault_rewrite::{self, FileChange, TxnFailure},
    vault_sync::{self, SyncState},
};

const TITLE_WIDTH: usize = 60;

/// Nothing was written. Every failure means that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Failure {
    pub(super) code: &'static str,
    pub(super) message: String,
    pub(super) exit_code: i32,
}

impl Failure {
    /// Something is in the way right now.
    fn blocked(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit_code: 1,
        }
    }

    /// The request cannot be right.
    fn refused(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            exit_code: 2,
            ..Self::blocked(code, message)
        }
    }

    /// The vault is not what the request was about.
    fn stale(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            exit_code: 3,
            ..Self::blocked(code, message)
        }
    }
}

impl From<TxnFailure> for Failure {
    fn from(failure: TxnFailure) -> Self {
        let message = match failure.hint {
            Some(hint) => format!("{}; {hint}", failure.message),
            None => failure.message,
        };
        match failure.code {
            "stale_note" => Self::stale(failure.code, message),
            code => Self::blocked(code, message),
        }
    }
}

fn unreadable(error: &io::Error) -> Failure {
    Failure::blocked(
        "journal_unreadable",
        format!("cannot read the conflict journal: {error}"),
    )
}

pub(super) enum Selection {
    Ids(Vec<String>),
    /// Every listed change that is safe to put back unseen.
    AllSafe,
}

pub(super) struct Request {
    pub(super) selection: Selection,
    /// `None` takes the default of each change.
    pub(super) choice: Option<String>,
    pub(super) revision: Option<String>,
    /// Whoever asks drew a list and has its revision.
    pub(super) is_client: bool,
    pub(super) dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Answered {
    pub(super) id: String,
    pub(super) title: String,
    /// The note to open.
    pub(super) path: String,
    /// The choice made, or null when an answer was taken back.
    pub(super) choice: Option<String>,
    /// Where the block is afterwards, or null when there is none to go to.
    pub(super) line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Create,
    Update,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct FileDiff {
    pub(super) path: String,
    pub(super) action: Action,
    /// Empty for a file that is not text.
    pub(super) rows: Vec<Row>,
}

/// What an answer or an undo did, or would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Outcome {
    pub(super) ok: bool,
    pub(super) schema_version: u32,
    pub(super) dry_run: bool,
    pub(super) label: String,
    /// What takes this back, or null when there is nothing to take back.
    pub(super) receipt: Option<String>,
    /// The list this is about. A preview says what to send with the answer.
    pub(super) revision: Option<String>,
    pub(super) answered: Vec<Answered>,
    pub(super) files: Vec<FileDiff>,
    /// Conflicts that are open afterwards.
    pub(super) remaining: usize,
}

/// Answering is Bryan's decision, so an agent cannot do it.
pub(super) fn refuse_agent() -> Result<(), Failure> {
    let (agent, warnings) = resolve_agent_for_records();
    if agent_present(agent.as_ref(), &warnings) {
        return Err(Failure::refused(
            "agent_refused",
            "agents can list conflicts but not answer them · ask Bryan",
        ));
    }
    match warnings.first() {
        Some(warning) => Err(Failure::refused(
            warning.code,
            format!("Bob cannot tell who is answering: {}", warning.message),
        )),
        None => Ok(()),
    }
}

/// Take the vault lock and finish what a crash left behind.
fn lock(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<ob::MaintenanceLock, Failure> {
    let lock = lock_vault_for("bob conflicts")
        .map_err(|error| Failure::blocked(error.code, error.message))?;
    let health = vault_sync::health(vault);
    if health.state == SyncState::Halted {
        return Err(Failure::blocked(
            "sync_halted",
            format!(
                "{} See {}",
                health.reason.unwrap_or_default(),
                health.runbook.unwrap_or_default()
            ),
        ));
    }
    if let Some(warning) = vault_rewrite::recover_pending(vault, child_env)? {
        eprintln!("bob conflicts: {warning}");
    }
    Ok(lock)
}

struct Target<'s> {
    change: &'s Change,
    item: &'s Item,
    choice: String,
}

pub(super) fn resolve(
    vault: &Path,
    child_env: &ChildEnv,
    request: &Request,
) -> Result<Outcome, Failure> {
    refuse_agent()?;
    let _lock = match request.dry_run {
        true => None,
        false => Some(lock(vault, child_env)?),
    };
    let survey =
        survey(vault, child_env, true).map_err(|error| unreadable(&error))?;
    let without_removed = report::revision(&survey.items, &[]);
    let with_removed = report::revision(&survey.items, &survey.removed);
    if let Some(revision) = &request.revision
        && ![&without_removed, &with_removed].contains(&revision)
    {
        return Err(Failure::stale(
            "stale_note",
            "the list has changed since you saw it; look at it again",
        ));
    }
    let targets = select(&survey, request)?;
    let is_removed = |target: &Target<'_>| survey.removed.contains(target.item);
    let revision = if targets.iter().any(is_removed) {
        with_removed
    } else {
        without_removed
    };
    match &request.revision {
        Some(given) if *given != revision && targets.iter().any(is_removed) => {
            return Err(Failure::stale(
                "stale_note",
                "that revision does not cover removed tasks; list them with --removed",
            ));
        }
        None if !request.dry_run && needs_revision(request, &targets) => {
            return Err(Failure::refused(
                "revision_required",
                "this needs the --revision of the list you saw; preview it with --dry-run",
            ));
        }
        _ => {}
    }

    let mut plan = Plan::new(vault, &survey);
    for target in &targets {
        plan.make(target)?;
    }
    refuse_clobbered(vault, child_env, &plan.paths())?;
    let answered = targets
        .iter()
        .map(|target| plan.answered(target))
        .collect::<Vec<_>>();
    let remaining = survey
        .open
        .iter()
        .filter(|change| {
            !targets
                .iter()
                .any(|it| it.change.opened.event == change.opened.event)
        })
        .filter(|change| {
            change.is_disputed()
                || !survey.evidence.is_settled(&change.opened.record)
        })
        .count();
    let mut outcome = Outcome {
        ok: true,
        schema_version: report::SCHEMA_VERSION,
        dry_run: request.dry_run,
        label: label(&targets),
        receipt: None,
        revision: Some(revision),
        answered,
        files: plan.files.iter().map(PlannedFile::diff).collect(),
        remaining,
    };
    if request.dry_run {
        return Ok(outcome);
    }

    let writer = Writer::new(vault, child_env);
    let replies = targets
        .iter()
        .map(|target| {
            Reply::answered(
                &target.change.opened.id,
                &target.change.heads,
                &target.choice,
                &writer.host,
                &writer.ts,
            )
        })
        .collect::<Vec<_>>();
    let applied = Applied::new(
        outcome.label.clone(),
        &replies,
        writer.written(&plan.files, survey.evidence.settings())?,
        &writer.host,
        &writer.ts,
    );
    writer.commit(&outcome.label, plan.files, &replies, &applied)?;
    outcome.receipt = Some(applied.id);
    Ok(outcome)
}

fn select<'s>(
    survey: &'s Survey<'_>,
    request: &Request,
) -> Result<Vec<Target<'s>>, Failure> {
    let ids = match &request.selection {
        Selection::AllSafe => {
            let safe = survey
                .items
                .iter()
                .filter(|item| item.bulk_safe)
                .map(|item| item.id.clone())
                .collect::<Vec<_>>();
            if safe.is_empty() {
                return Err(Failure::refused(
                    "nothing_safe",
                    match survey.items.len() {
                        0 => "nothing is in conflict".to_string(),
                        count => format!(
                            "nothing here is safe to put back unseen; {count} need an answer each"
                        ),
                    },
                ));
            }
            safe
        }
        Selection::Ids(ids) => {
            let mut seen = BTreeSet::new();
            ids.iter()
                .filter(|id| seen.insert(id.as_str()))
                .cloned()
                .collect()
        }
    };
    ids.iter()
        .map(|id| {
            let (item, change) = survey.find(id).ok_or_else(|| {
                Failure::stale(
                    "not_open",
                    format!(
                        "{id} is not open; it was answered, or the vault has the change again"
                    ),
                )
            })?;
            let choice = match (&request.selection, &request.choice) {
                (Selection::AllSafe, _) => RESTORE,
                (_, Some(choice)) => choice,
                (_, None) => &item.default,
            };
            if !item.choices.iter().any(|offered| offered.key == choice) {
                let offered = item
                    .choices
                    .iter()
                    .map(|choice| choice.key.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                let reason = item
                    .reason
                    .as_ref()
                    .map(|reason| format!(" {reason}"))
                    .unwrap_or_default();
                return Err(Failure::refused(
                    "choice_unavailable",
                    format!(
                        "\"{}\" has no choice \"{choice}\", only {offered}.{reason}",
                        short(&item.title)
                    ),
                ));
            }
            Ok(Target {
                change,
                item,
                choice: choice.to_string(),
            })
        })
        .collect()
}

/// One reversible answer typed by a person stands on its own. Everything else
/// has to say which list it is about.
fn needs_revision(request: &Request, targets: &[Target<'_>]) -> bool {
    let is_destructive = |target: &Target<'_>| {
        target
            .item
            .choices
            .iter()
            .any(|choice| choice.key == target.choice && choice.destructive)
    };
    request.is_client
        || targets.len() > 1
        || matches!(request.selection, Selection::AllSafe)
        || targets.iter().any(is_destructive)
}

struct PlannedFile {
    path: String,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
    /// The answer replaces or deletes the file as a whole.
    is_whole: bool,
}

impl PlannedFile {
    fn diff(&self) -> FileDiff {
        let text = |bytes: &Option<Vec<u8>>| match bytes {
            Some(bytes) => std::str::from_utf8(bytes).ok().map(str::to_owned),
            None => Some(String::new()),
        };
        FileDiff {
            path: self.path.clone(),
            action: match (&self.before, &self.after) {
                (None, _) => Action::Create,
                (_, None) => Action::Delete,
                _ => Action::Update,
            },
            rows: match (text(&self.before), text(&self.after)) {
                (Some(before), Some(after)) => {
                    report::note_rows(&before, &after)
                }
                _ => Vec::new(),
            },
        }
    }
}

/// The answers of one selection, each planned on top of the ones before it.
struct Plan<'e, 'v> {
    vault: &'e Path,
    evidence: &'e Evidence<'v>,
    queue: &'e Queue,
    files: Vec<PlannedFile>,
    /// Per change: the note and what its block should read.
    blocks: BTreeMap<String, Effect>,
}

impl<'e, 'v> Plan<'e, 'v> {
    fn new(vault: &'e Path, survey: &'e Survey<'v>) -> Self {
        Self {
            vault,
            evidence: &survey.evidence,
            queue: &survey.queue,
            files: Vec::new(),
            blocks: BTreeMap::new(),
        }
    }

    fn make(&mut self, target: &Target<'_>) -> Result<(), Failure> {
        let record = &target.change.opened.record;
        let effect = match target.choice.as_str() {
            // Sync makes a queued change. The answer only allows it.
            KEEP | RETRY => return Ok(()),
            DISMISS => match self.dropped(record).transpose() {
                Some(effect) => effect,
                None => return Ok(()),
            },
            // An earlier answer of this selection can bring this one along.
            _ if self.evidence.is_settled(record) => return Ok(()),
            RESTORE => apply::restore(self.evidence, record),
            DELETE => apply::delete(self.evidence, record),
            other => Err(format!("This bob does not know \"{other}\".")),
        }
        .map_err(|reason| {
            Failure::stale(
                "stale_note",
                format!("\"{}\": {reason}", short(&target.item.title)),
            )
        })?;
        let bytes = || {
            self.evidence
                .note(&effect.path)
                .map(|note| note.bytes.clone())
        };
        match self.files.iter_mut().find(|file| file.path == effect.path) {
            Some(file) => {
                file.after.clone_from(&effect.after);
                file.is_whole |= record.unit.is_none();
            }
            None => {
                let before = bytes();
                self.files.push(PlannedFile {
                    path: effect.path.clone(),
                    before,
                    after: effect.after.clone(),
                    is_whole: record.unit.is_none(),
                });
            }
        }
        self.evidence.plan(&effect.path, effect.after.clone());
        self.blocks.insert(target.item.id.clone(), effect);
        Ok(())
    }

    /// What has to change in a note when a queued change is dropped.
    fn dropped(&self, record: &ChangeRecord) -> Result<Option<Effect>, String> {
        let id = record.operation.as_deref();
        let queued = self
            .queue
            .streams
            .queued
            .iter()
            .find(|change| Some(change.event.as_str()) == id);
        let Some(queued) = queued else {
            return Ok(None);
        };
        let settled = reading::settle(self.vault, self.evidence, queued)?;
        Ok(settled.and_then(|settled| {
            Some(Effect::text(&settled.reference, settled.after?, None))
        }))
    }

    /// Notes an answer edits. A whole file was compared byte for byte.
    fn paths(&self) -> Vec<PathBuf> {
        self.files
            .iter()
            .filter(|file| !file.is_whole)
            .map(|file| PathBuf::from(&file.path))
            .collect()
    }

    fn answered(&self, target: &Target<'_>) -> Answered {
        let item = target.item;
        let effect = self.blocks.get(&item.id);
        let path = effect.map_or(&item.path, |effect| &effect.path);
        let line = match (target.choice.as_str(), effect) {
            (KEEP | RETRY | DISMISS, _)
                if item.line_role == Some(report::LineRole::Block) =>
            {
                self.line_of(target, path)
            }
            (_, Some(effect)) if effect.block.is_some() => {
                self.line_of(target, path)
            }
            _ => None,
        };
        Answered {
            id: item.id.clone(),
            title: item.title.clone(),
            path: path.clone(),
            choice: Some(target.choice.clone()),
            line,
        }
    }

    /// The block's line once all of the selection is made.
    fn line_of(&self, target: &Target<'_>, path: &str) -> Option<usize> {
        let record = &target.change.opened.record;
        if let Some(block) = self
            .blocks
            .get(&target.item.id)
            .and_then(|it| it.block.as_ref())
        {
            let flat = |text: &str| {
                text.lines().map(str::trim).collect::<Vec<_>>().join("\n")
            };
            let wanted = flat(block);
            let note = self.evidence.note(path)?;
            let mut same = note
                .blocks
                .iter()
                .filter(|other| flat(&other.excerpt.text) == wanted);
            if let (Some(only), None) = (same.next(), same.next()) {
                return Some(only.excerpt.line);
            }
        }
        self.evidence
            .current(record)
            .filter(|(at, _)| at == path)
            .map(|(_, block)| block.excerpt.line)
    }
}

/// A note that was just saved over with another note's text must go through
/// the guard of vault sync first. Committing it here would hide it from that.
fn refuse_clobbered(
    vault: &Path,
    child_env: &ChildEnv,
    paths: &[PathBuf],
) -> Result<(), Failure> {
    let paths = paths
        .iter()
        .filter(|path| vault_clobber::is_clobber_scan_path(path))
        .collect::<Vec<_>>();
    if paths.is_empty() {
        return Ok(());
    }
    let failed = |error: String| {
        Failure::blocked(
            "io",
            format!(
                "could not compare the notes with their last commit: {error}"
            ),
        )
    };
    let output = ob::git_command(vault, child_env)
        .args(["diff", "--name-only", "--diff-filter=M", "-z", "HEAD", "--"])
        .args(&paths)
        .output()
        .map_err(|error| failed(error.to_string()))?;
    if !output.status.success() {
        return Err(failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let edited = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(String::from_utf8_lossy(path).into_owned()))
        .collect::<Vec<_>>();
    let hits = vault_clobber::detect_clobbers(vault, child_env, &edited)
        .map_err(failed)?;
    match hits.first() {
        None => Ok(()),
        Some(hit) => Err(Failure::blocked(
            "clobbered_note",
            format!(
                "{} looks overwritten with the text of {}; run bob vault-sync, then try again",
                hit.path.display(),
                hit.matched_note.display()
            ),
        )),
    }
}

/// Writes one answer or undo as this machine, now.
struct Writer<'a> {
    vault: &'a Path,
    child_env: &'a ChildEnv,
    host: String,
    ts: String,
}

impl<'a> Writer<'a> {
    fn new(vault: &'a Path, child_env: &'a ChildEnv) -> Self {
        Self {
            vault,
            child_env,
            host: vault_sync::hostname_slug(),
            ts: pref_journal::event_timestamp()
                .to_rfc3339_opts(SecondsFormat::Secs, false),
        }
    }

    fn written(
        &self,
        files: &[PlannedFile],
        settings: &crate::native::note_tasks::NoteTaskSettings,
    ) -> Result<Vec<Written>, Failure> {
        let blob = |bytes: &Option<Vec<u8>>| {
            bytes
                .as_ref()
                .map(|bytes| {
                    vault_sync::store_blob(self.vault, self.child_env, bytes)
                        .map_err(|error| Failure::blocked("io", error))
                })
                .transpose()
        };
        let text = |bytes: &Option<Vec<u8>>| {
            bytes
                .as_ref()
                .and_then(|bytes| String::from_utf8(bytes.clone()).ok())
                .unwrap_or_default()
        };
        let tasks = |file: &PlannedFile, bytes: &Option<Vec<u8>>| {
            if !file.path.ends_with(".md") {
                return BTreeSet::new();
            }
            vault_block_merge::census(&text(bytes), settings)
                .tasks
                .into_iter()
                .filter_map(|task| task.id)
                .collect::<BTreeSet<_>>()
        };
        files
            .iter()
            .filter(|file| file.before != file.after)
            .map(|file| {
                Ok(Written {
                    path: file.path.clone(),
                    before: blob(&file.before)?,
                    after: blob(&file.after)?,
                    back: (!file.is_whole).then(|| {
                        Splice::between(&text(&file.after), &text(&file.before))
                    }),
                    took_out: tasks(file, &file.before)
                        .difference(&tasks(file, &file.after))
                        .cloned()
                        .collect(),
                })
            })
            .collect()
    }

    /// Notes and journal land in one commit or not at all.
    fn commit(
        &self,
        label: &str,
        files: Vec<PlannedFile>,
        replies: &[Reply],
        applied: &Applied,
    ) -> Result<(), Failure> {
        let line = |event: serde_json::Result<String>| {
            event.map(|line| format!("{line}\n")).map_err(|error| {
                Failure::blocked("internal", error.to_string())
            })
        };
        let mut lines = String::new();
        for reply in replies {
            lines.push_str(&line(serde_json::to_string(reply))?);
        }
        lines.push_str(&line(serde_json::to_string(applied))?);
        let journal = format!("{}/{}.jsonl", CONFLICTS.dir, self.host);
        let mut changes = files
            .into_iter()
            .filter(|file| file.before != file.after)
            .map(|file| FileChange {
                path: file.path,
                before: file.before,
                after: file.after,
                force_add: false,
            })
            .collect::<Vec<_>>();
        changes.push(
            FileChange::append(self.vault, &journal, &lines).map_err(
                |error| Failure::blocked("io", format!("{journal}: {error}")),
            )?,
        );
        let mut subject = label.to_string();
        if let Some(first) = subject.get_mut(..1) {
            first.make_ascii_lowercase();
        }
        vault_rewrite::commit_locked(
            self.vault,
            self.child_env,
            &format!("conflicts: {subject}"),
            changes,
        )?;
        Ok(())
    }
}

/// Take the last answer of this machine back, all of its selection included.
pub(super) fn undo(
    vault: &Path,
    child_env: &ChildEnv,
    receipt: Option<&str>,
    is_client: bool,
) -> Result<Outcome, Failure> {
    refuse_agent()?;
    if is_client && receipt.is_none() {
        return Err(Failure::refused(
            "receipt_required",
            "this needs the --receipt of the answer you saw",
        ));
    }
    let _lock = lock(vault, child_env)?;
    let writer = Writer::new(vault, child_env);
    let survey =
        survey(vault, child_env, false).map_err(|error| unreadable(&error))?;
    let (answer, changes) = last_answer(&survey.ledger, &writer.host, receipt)?;
    if super::is_made(vault, &survey.ledger, &changes)
        .map_err(|error| unreadable(&error))?
    {
        return Err(Failure::stale(
            "superseded_receipt",
            format!(
                "sync has made the change since \"{}\"; change the note by hand",
                answer.label
            ),
        ));
    }

    let evidence = &survey.evidence;
    let mut files = Vec::new();
    for file in &answer.files {
        files.push(turned_back(evidence, file)?);
    }
    let paths = files
        .iter()
        .filter(|file| !file.is_whole)
        .map(|file| PathBuf::from(&file.path))
        .collect::<Vec<_>>();
    refuse_clobbered(vault, child_env, &paths)?;
    let replies = changes
        .iter()
        .map(|change| {
            Reply::reopened(
                &change.opened.id,
                &change.heads,
                &writer.host,
                &writer.ts,
            )
        })
        .collect::<Vec<_>>();
    let undone = answer.undone(
        &replies,
        writer.written(&files, evidence.settings())?,
        &writer.host,
        &writer.ts,
    );
    let diffs = files.iter().map(PlannedFile::diff).collect::<Vec<_>>();
    let label = format!("Undid: {}", answer.label);
    let reopened = changes
        .iter()
        .map(|change| Answered {
            id: change.opened.id.clone(),
            title: change.opened.record.title.clone(),
            path: change.opened.record.path.clone(),
            choice: None,
            line: None,
        })
        .collect::<Vec<_>>();
    writer.commit(&label, files, &replies, &undone)?;
    let after = super::standing(vault, child_env)
        .map_err(|error| unreadable(&error))?;
    let answered = reopened
        .into_iter()
        .map(|mut change| {
            if let Some(item) =
                after.items.iter().find(|item| item.id == change.id)
            {
                change.path.clone_from(&item.path);
                change.line = item.line;
            }
            change
        })
        .collect();
    Ok(Outcome {
        ok: true,
        schema_version: report::SCHEMA_VERSION,
        dry_run: false,
        label,
        receipt: None,
        revision: None,
        answered,
        files: diffs,
        remaining: after.items.len(),
    })
}

fn last_answer<'l>(
    ledger: &'l Ledger,
    host: &str,
    receipt: Option<&str>,
) -> Result<(&'l Applied, Vec<&'l Change>), Failure> {
    let last = ledger.last_answer(host);
    if let Some(receipt) = receipt
        && last.is_none_or(|last| last.id != receipt)
    {
        let is_known = ledger.applied.iter().any(|it| it.id == receipt);
        return Err(if is_known {
            Failure::stale(
                "superseded_receipt",
                format!("{receipt} is not the last answer given here any more"),
            )
        } else {
            Failure::refused(
                "unknown_receipt",
                format!("no answer has the receipt {receipt}"),
            )
        });
    }
    let answer = last.ok_or_else(|| {
        Failure::refused(
            "nothing_to_undo",
            "no answer was given on this machine that could be taken back",
        )
    })?;
    let changes = ledger.answered_by(answer).ok_or_else(|| {
        Failure::stale(
            "superseded_receipt",
            format!(
                "\"{}\" has been answered again since, so it stays",
                answer.label
            ),
        )
    })?;
    Ok((answer, changes))
}

/// The file without what an answer did to it. Later edits elsewhere in a note
/// stay; one in the same place is in the way.
fn turned_back(
    evidence: &Evidence<'_>,
    file: &Written,
) -> Result<PlannedFile, Failure> {
    let name = note_name(&file.path);
    let in_the_way = || {
        Failure::stale(
            "overlapping_edit",
            format!(
                "{name} was edited in the same place since; change it by hand"
            ),
        )
    };
    let lost = |what: &str| {
        Failure::blocked(
            "undo_unavailable",
            format!("the {what} version of {name} cannot be read from Git"),
        )
    };
    let after = match &file.after {
        Some(blob) => {
            Some(evidence.cat_file(blob).ok_or_else(|| lost("answered"))?)
        }
        None => None,
    };
    let before = match (&file.before, &file.back, &after) {
        (None, ..) => None,
        (Some(_), Some(back), Some(after)) => {
            let text = std::str::from_utf8(after)
                .ok()
                .and_then(|after| Splice::apply(back, after))
                .ok_or_else(|| lost("earlier"))?;
            Some(text.into_bytes())
        }
        (Some(blob), ..) => {
            Some(evidence.cat_file(blob).ok_or_else(|| lost("earlier"))?)
        }
    };
    let now = evidence.note(&file.path).map(|note| note.bytes.clone());
    if now.is_none() && evidence.exists(&file.path) {
        return Err(Failure::blocked("io", format!("cannot read {name}")));
    }
    let is_whole = file.back.is_none();
    let wanted = if now == after {
        before
    } else if now == before {
        // Somebody turned it back already.
        now.clone()
    } else {
        let text = |bytes: &Option<Vec<u8>>| {
            bytes
                .as_ref()
                .filter(|_| !is_whole)
                .and_then(|bytes| String::from_utf8(bytes.clone()).ok())
                .ok_or_else(in_the_way)
        };
        let merged = vault_block_merge::plan(&MergeInput {
            base: &text(&after)?,
            local: &text(&now)?,
            remote: &text(&before)?,
            policy: MergePolicy {
                prefer: Side::Local,
                insert_first: Side::Local,
            },
            settings: evidence.settings(),
        });
        match merged {
            MergeOutcome::Merged(merged) if merged.set_asides.is_empty() => {
                Some(merged.text.into_bytes())
            }
            _ => return Err(in_the_way()),
        }
    };
    Ok(PlannedFile {
        path: file.path.clone(),
        before: now,
        after: wanted,
        is_whole,
    })
}

/// What a receipt says was done.
fn label(targets: &[Target<'_>]) -> String {
    let [target] = targets else {
        let restored = targets.iter().all(|it| {
            it.choice == RESTORE
                && it.change.opened.record.change
                    == conflict_journal::Change::Missing
        });
        return if restored {
            format!("Restored {} tasks", targets.len())
        } else {
            format!("Answered {} conflicts", targets.len())
        };
    };
    let item = target.item;
    let record = &target.change.opened.record;
    let name = note_name(&item.path);
    let title = format!("\"{}\"", short(&item.title));
    match (item.kind, target.choice.as_str()) {
        (Kind::File, KEEP) => format!("Kept {name} as it is"),
        (Kind::File, DELETE) => format!("Deleted {name}"),
        (Kind::File, _) => format!("Replaced {name} with its other version"),
        (_, RETRY) => format!("Retrying the change to {title} in {name}"),
        (Kind::Queue, DISMISS) if record.unit.is_none() => {
            format!("Dropped {}", item.title.to_lowercase())
        }
        (_, DISMISS) => format!("Dropped the change to {title} in {name}"),
        (Kind::Task, KEEP) => format!("Left {title} out of {name}"),
        (_, KEEP) => format!("Kept {title} in {name} as it is"),
        (_, DELETE) => format!("Deleted {title} from {name}"),
        _ => match record.change {
            conflict_journal::Change::Missing => {
                format!("Restored {title} in {name}")
            }
            conflict_journal::Change::Move => {
                format!("Moved {title} in {name}")
            }
            _ => format!("Used the other version of {title} in {name}"),
        },
    }
}

fn short(title: &str) -> String {
    if title.chars().count() <= TITLE_WIDTH {
        return title.to_string();
    }
    let start = title.chars().take(TITLE_WIDTH - 1).collect::<String>();
    format!("{}…", start.trim_end())
}
