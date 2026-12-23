//! What a cycle does with the conflict journal outside a merge.
//!
//! The clobber and loss guards write their events here, next to the ones a
//! merge writes, and so does whatever takes back an unfinished merge that
//! somebody has typed into. Each cycle also saves an answer for every open
//! change that is back in the vault, stages journals Git would ignore, and
//! sends at most one notification about whatever is still open.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, SecondsFormat, TimeDelta};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    conflict_copy_path, display_path, git_cat_file, git_output, git_path,
    git_success, git_success_os, git_unstage_path, hash_object, hostname_slug,
    path_is_tracked, rev_parse, same_copy, warn, write_conflict_copy_bytes,
    write_planned_note, CycleError, StatusEntry, StatusRecord,
};
use crate::native::{
    conflict_journal::{
        self, Change, ChangeRecord, Entry, Journal, Reply, Version, FIXED,
        INTERRUPTED, OPENED,
    },
    conflicts::{self, note_name, Item, Kind},
    desktop_notify, note_tasks,
    ob::ChildEnv,
    pref_journal::{self, Namespace, CONFLICTS, NOTE_QUEUE},
    style::Styler,
    vault_block_merge::{census, Anchor, BlockUnit, Excerpt, Side, TaskBlock},
    vault_clobber::ClobberHit,
    vault_task_loss::{Scan, TaskLossRecord},
};

/// How long an open conflict stays quiet before it is brought up again.
const REMIND_AFTER: TimeDelta = TimeDelta::hours(2);
const TITLE_WIDTH: usize = 60;
/// Where journal lines wait, in the Git directory, while an unfinished merge
/// is taken back.
pub(super) const JOURNAL_STASH: &str = "bob-conflict-journal.jsonl";

/// When this machine last spoke up, and about which changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Reminder {
    sent_at: String,
    ids: Vec<String>,
}

pub(super) struct Notice {
    pub(super) body: Option<String>,
    /// What to remember once `body` is sent.
    pub(super) reminder: Option<Reminder>,
}

fn journal_error(error: &io::Error) -> CycleError {
    CycleError::fatal(format!("the conflict journal: {error}"))
}

/// This host's journal, to be committed with the notes. There may be none
/// when another host's journal has the event already.
fn own_journal(vault: &Path, host: &str) -> Option<PathBuf> {
    let path = Path::new(CONFLICTS.dir).join(format!("{host}.jsonl"));
    vault.join(&path).is_file().then_some(path)
}

pub(super) fn timestamp() -> String {
    pref_journal::event_timestamp().to_rfc3339_opts(SecondsFormat::Secs, false)
}

fn journal_files(
    vault: &Path,
    namespace: Namespace,
) -> Result<Vec<String>, CycleError> {
    let entries = match fs::read_dir(vault.join(namespace.dir)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(journal_error(&error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let name = entry.map_err(|error| journal_error(&error))?.file_name();
        let path = format!("{}/{}", namespace.dir, name.to_string_lossy());
        if path.ends_with(".jsonl") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// The journals on disk. Events `revision` does not have yet are recent.
fn read_journal(
    vault: &Path,
    child_env: &ChildEnv,
    revision: &str,
) -> Result<Journal, CycleError> {
    let mut journal = Journal::default();
    for path in journal_files(vault, CONFLICTS)? {
        let bytes = fs::read(vault.join(&path))
            .map_err(|error| CycleError::fatal(format!("{path}: {error}")))?;
        let published = committed(vault, child_env, revision, &path)?;
        // The merge step and `bob conflicts` warn about unreadable records.
        journal.read(&path, &bytes, &published);
    }
    Ok(journal)
}

fn committed(
    vault: &Path,
    child_env: &ChildEnv,
    revision: &str,
    path: &str,
) -> Result<Vec<u8>, CycleError> {
    rev_parse(vault, child_env, &format!("{revision}:{path}"))?
        .map_or(Ok(Vec::new()), |blob| git_cat_file(vault, child_env, &blob))
}

/// The blob of these exact bytes, stored so it can be read back.
pub(super) fn store_blob(
    vault: &Path,
    child_env: &ChildEnv,
    bytes: &[u8],
) -> Result<String, CycleError> {
    hash_object(vault, child_env, &["-w"], bytes)
}

/// Whether Git can have put this text in the working tree while an operation
/// is unfinished: merged, with its conflict markers, or as one of the versions
/// it has of the note. Then nobody typed it.
pub(super) fn is_from_git(
    vault: &Path,
    child_env: &ChildEnv,
    path: &str,
    bytes: &[u8],
) -> Result<bool, CycleError> {
    let blob = hash_object(vault, child_env, &["--path", path], bytes)?;
    for tree in ["AUTO_MERGE", ":0", ":1", ":2", ":3", "HEAD"] {
        let known = rev_parse(vault, child_env, &format!("{tree}:{path}"))?;
        if known.as_ref() == Some(&blob) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Sets text aside that sync is about to take out of a note.
pub(super) struct Rescue<'a> {
    vault: &'a Path,
    child_env: &'a ChildEnv,
    host: String,
    head: String,
    journal: Journal,
}

impl<'a> Rescue<'a> {
    pub(super) fn new(
        vault: &'a Path,
        child_env: &'a ChildEnv,
    ) -> Result<Self, CycleError> {
        Ok(Self {
            vault,
            child_env,
            host: hostname_slug(),
            head: rev_parse(vault, child_env, "HEAD")?.ok_or_else(|| {
                CycleError::fatal("a note to set aside needs a HEAD commit")
            })?,
            journal: read_journal(vault, child_env, "HEAD")?,
        })
    }

    /// Text that looks like another note, saved over this one. `HEAD` is both
    /// what the note was and what stays in it.
    pub(super) fn clobber(
        &mut self,
        hit: &ClobberHit,
        bytes: &[u8],
        copied_at: &str,
    ) -> Result<PathBuf, CycleError> {
        let kept = self.at_head(&hit.path)?;
        let result = kept.blob.clone();
        self.save("clobber", bytes, [kept.clone(), kept], result, copied_at)
    }

    /// Text typed into a note of an unfinished merge, rebase, or cherry-pick.
    /// What the note reads in the end is not known yet.
    pub(super) fn interrupted(
        &mut self,
        path: &Path,
        bytes: &[u8],
        copied_at: &str,
    ) -> Result<PathBuf, CycleError> {
        let kept = self.at_head(path)?;
        let base = self.common(path)?.unwrap_or_else(|| kept.clone());
        self.save(INTERRUPTED, bytes, [base, kept], None, copied_at)
    }

    /// Save the text before anything replaces it: a copy, then its event.
    /// Only after both are on disk may the note change, so a crash leaves the
    /// note alone or leaves a record. The next cycle finds the same record
    /// and the same copy.
    fn save(
        &mut self,
        cause: &str,
        bytes: &[u8],
        [base, kept]: [Version; 2],
        result: Option<String>,
        copied_at: &str,
    ) -> Result<PathBuf, CycleError> {
        let (vault, child_env) = (self.vault, self.child_env);
        let path = kept.path.clone();
        let mut record = ChangeRecord {
            cause: cause.to_string(),
            path: path.clone(),
            change: Change::File,
            unit: None,
            title: path.clone(),
            block_id: None,
            from: Side::Local,
            kept: Side::Remote,
            base,
            local: Version {
                commit: None,
                path: path.clone(),
                blob: Some(store_blob(vault, child_env, bytes)?),
                host: Some(self.host.clone()),
            },
            result,
            remote: kept,
            before: None,
            current: None,
            proposed: None,
            anchor: Anchor::default(),
            proposed_anchor: None,
            copy: None,
            moved_to: None,
            operation: None,
        };
        let note = Path::new(&path);
        let known = self
            .journal
            .known_copy(&record)
            .map(PathBuf::from)
            .filter(|copy| {
                fs::read(vault.join(copy)).is_ok_and(|kept| kept == bytes)
            })
            .or_else(|| {
                let wanted = conflict_copy_path(note, &self.host, copied_at);
                same_copy(vault, &wanted, copied_at, bytes)
            });
        let copy = match known {
            Some(copy) => copy,
            None => write_conflict_copy_bytes(
                vault, note, &self.host, copied_at, bytes,
            )?,
        };
        record.copy = Some(display_path(&copy));
        let events = self.journal.open(
            vec![record],
            &conflict_journal::incident_id(&self.head, &self.host, cause),
            &self.host,
            &timestamp(),
        );
        if !events.is_empty() {
            conflict_journal::append(vault, &self.host, &events)
                .map_err(|error| journal_error(&error))?;
        }
        Ok(copy)
    }

    fn rev(&self, revision: &str) -> Result<Option<String>, CycleError> {
        rev_parse(self.vault, self.child_env, revision)
    }

    fn at_head(&self, path: &Path) -> Result<Version, CycleError> {
        let path = display_path(path);
        Ok(Version {
            commit: Some(self.head.clone()),
            blob: self.rev(&format!("{}:{path}", self.head))?,
            path,
            host: Some(self.host.clone()),
        })
    }

    /// The version both sides of the conflict in this note started from.
    fn common(&self, path: &Path) -> Result<Option<Version>, CycleError> {
        let path = display_path(path);
        let Some(staged) = self.rev(&format!(":1:{path}"))? else {
            return Ok(None);
        };
        let is_merge = self.rev("MERGE_HEAD")?.is_some();
        let commit = if is_merge {
            let output = git_output(
                self.vault,
                self.child_env,
                ["merge-base", "HEAD", "MERGE_HEAD"],
            )?;
            // Histories without a common commit have no base either.
            let commit = String::from_utf8_lossy(&output.stdout);
            output.status.success().then(|| commit.trim().to_string())
        } else {
            match self.rev("CHERRY_PICK_HEAD^")? {
                Some(commit) => Some(commit),
                None => self.rev("REBASE_HEAD^")?,
            }
        };
        let committed = match &commit {
            Some(commit) => self.rev(&format!("{commit}:{path}"))?,
            None => None,
        };
        // Several merge bases make Git invent a version that no commit has
        // and that is gone after a while, so a real one is used instead.
        let is_known = committed
            .as_ref()
            .is_some_and(|blob| is_merge || *blob == staged);
        Ok(Some(Version {
            commit: commit.filter(|_| is_known),
            path,
            blob: committed.filter(|_| is_known).or(Some(staged)),
            host: None,
        }))
    }

    pub(super) fn journal(&self) -> Option<PathBuf> {
        own_journal(self.vault, &self.host)
    }
}

/// Take back a merge, rebase, or cherry-pick. Git would take back this
/// machine's journal with it, and the copies that are staged.
pub(super) fn abort(
    vault: &Path,
    child_env: &ChildEnv,
    operation: &str,
) -> Result<(), CycleError> {
    stash_journal(vault, child_env)?;
    let aborted = git_success(vault, child_env, [operation, "--abort"]);
    restore_journal(vault, child_env)?;
    aborted
}

/// Take what is new in this machine's journal out of Git's reach, and the
/// copies it names. [`restore_journal`] brings it back, in the next cycle at
/// the latest.
pub(super) fn stash_journal(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<(), CycleError> {
    let journal =
        Path::new(CONFLICTS.dir).join(format!("{}.jsonl", hostname_slug()));
    let stash = git_path(vault, child_env, JOURNAL_STASH)?;
    let path = display_path(&journal);
    let head = committed(vault, child_env, "HEAD", &path)?;
    // Lines of the other side are there as well, and come with it again.
    let mut old = lines(&head);
    for tree in ["AUTO_MERGE", "MERGE_HEAD"] {
        old.extend(lines(&committed(vault, child_env, tree, &path)?));
    }
    // The merge step puts some there before it calls `abort`.
    let mut kept = lines(&read_or_empty(&stash)?);
    for line in lines(&read_or_empty(&vault.join(&journal))?) {
        if !old.contains(&line)
            && !kept.contains(&line)
            && outlives_abort(&line)
        {
            kept.push(line);
        }
    }
    if kept.is_empty() {
        return Ok(());
    }
    write_planned_note(vault, &stash, (kept.join("\n") + "\n").as_bytes())?;
    for line in &kept {
        let event = serde_json::from_str::<Value>(line).unwrap_or_default();
        if let Some(copy) = event["copy"].as_str()
            && Path::new(copy).starts_with(super::CONFLICTS_DIR)
        {
            git_unstage_path(vault, child_env, Path::new(copy))?;
        }
    }
    if head.is_empty() {
        git_unstage_path(vault, child_env, &journal)?;
        match fs::remove_file(vault.join(&journal)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(journal_error(&error))
            }
            _ => Ok(()),
        }
    } else {
        git_success_os(
            vault,
            child_env,
            &["checkout", "-q", "HEAD", "--"].map(OsStr::new),
            &journal,
        )
    }
}

/// Whether an event has to be kept when a merge is taken back. What the merge
/// itself set aside is found again when it is made again.
fn outlives_abort(line: &str) -> bool {
    serde_json::from_str::<Value>(line).is_ok_and(|event| {
        event.is_object()
            && !(event["kind"] == OPENED && event["cause"] == "merge")
    })
}

/// Bring back what [`stash_journal`] put away.
pub(super) fn restore_journal(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<(), CycleError> {
    let stash = git_path(vault, child_env, JOURNAL_STASH)?;
    if !stash.exists() {
        return Ok(());
    }
    let mut missing = lines(&read_or_empty(&stash)?);
    let host = hostname_slug();
    let journal = pref_journal::host_journal_path(vault, CONFLICTS, &host);
    let known = lines(&read_or_empty(&journal)?);
    missing.retain(|line| !known.contains(line));
    if !missing.is_empty() {
        conflict_journal::append_lines(vault, CONFLICTS, &host, &missing)
            .map_err(|error| journal_error(&error))?;
    }
    fs::remove_file(&stash).map_err(|error| journal_error(&error))
}

fn read_or_empty(path: &Path) -> Result<Vec<u8>, CycleError> {
    match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        read => read.map_err(|error| journal_error(&error)),
    }
}

fn lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// Leave out tasks that are a conflict already, or that an answer took out.
/// What a merge set aside makes the working tree differ from `origin/master`
/// until it is pushed, and an open conflict says more about a task than its
/// absence does.
pub(super) fn drop_known_losses(
    vault: &Path,
    child_env: &ChildEnv,
    scan: &mut Scan,
) -> Result<(), CycleError> {
    if scan.pending.is_empty() && scan.confirmed.is_empty() {
        return Ok(());
    }
    let journal = read_journal(vault, child_env, "refs/remotes/origin/master")?;
    let ledger =
        conflicts::read(vault).map_err(|error| journal_error(&error))?;
    let is_open = |path: &str, id: &str| {
        ledger.changes.iter().any(|change| {
            let record = &change.opened.record;
            change.state != conflicts::State::Answered
                && record.operation.is_none()
                && record.path == path
                && record.block_id.as_deref() == Some(id)
        })
    };
    let is_new = |path: &str, id: &str| {
        !journal.explains(path, id) && !is_open(path, id)
    };
    scan.pending.retain(|loss| is_new(&loss.path, &loss.id));
    scan.would_report
        .retain(|loss| is_new(&loss.path, &loss.id));
    scan.confirmed.retain(|loss| is_new(&loss.path, &loss.id));
    Ok(())
}

/// Write one event per confirmed loss: a conflict for a task something still
/// links to, a quiet removal for any other.
pub(super) fn record_losses(
    vault: &Path,
    child_env: &ChildEnv,
    losses: &[TaskLossRecord],
) -> Result<Option<PathBuf>, CycleError> {
    let host = hostname_slug();
    let settings = note_tasks::read_settings(vault);
    let mut by_note = BTreeMap::<(&str, &str), Vec<&TaskLossRecord>>::new();
    for loss in losses {
        by_note
            .entry((&loss.base_commit, &loss.path))
            .or_default()
            .push(loss);
    }
    let mut journal =
        read_journal(vault, child_env, "refs/remotes/origin/master")?;
    let mut events = Vec::new();
    for ((commit, path), losses) in by_note {
        let blob = rev_parse(vault, child_env, &format!("{commit}:{path}"))?;
        let text = match &blob {
            Some(blob) => git_cat_file(vault, child_env, blob)?,
            None => Vec::new(),
        };
        let text = String::from_utf8_lossy(&text);
        let tasks = census(&text, &settings).tasks;
        let base = Version {
            commit: Some(commit.to_string()),
            path: path.to_string(),
            blob,
            host: None,
        };
        let now = match fs::read(vault.join(path)) {
            Ok(bytes) => Some(store_blob(vault, child_env, &bytes)?),
            Err(_) => None,
        };
        let is_linked = |loss: &TaskLossRecord| loss.kind == "linked";
        let mut linked = Vec::new();
        let mut unlinked = Vec::new();
        for loss in &losses {
            let at = tasks
                .iter()
                .position(|task| task.id.as_ref() == Some(&loss.id));
            // The block of a lost parent shows this task too.
            let mut above = at.and_then(|at| tasks[at].parent);
            let mut is_shown = false;
            while let Some(parent) = above {
                is_shown |= losses.iter().any(|other| {
                    tasks[parent].id.as_ref() == Some(&other.id)
                        && (is_linked(other) || !is_linked(loss))
                });
                above = tasks[parent].parent;
            }
            if is_shown {
                continue;
            }
            let block = match at {
                Some(at) => tasks[at].clone(),
                None => bare_block(loss, &text),
            };
            let record = ChangeRecord {
                cause: "task_loss".to_string(),
                path: path.to_string(),
                change: Change::Missing,
                unit: Some(BlockUnit::Task),
                title: block.title,
                block_id: Some(loss.id.clone()),
                from: Side::Remote,
                kept: Side::Local,
                base: base.clone(),
                local: Version {
                    commit: None,
                    path: path.to_string(),
                    blob: now.clone(),
                    host: Some(host.clone()),
                },
                remote: base.clone(),
                result: now.clone(),
                before: Some(block.excerpt.clone()),
                current: None,
                proposed: Some(block.excerpt),
                proposed_anchor: Some(block.anchor.clone()),
                anchor: block.anchor,
                copy: None,
                moved_to: None,
                operation: None,
            };
            if is_linked(loss) {
                linked.push(record);
            } else {
                unlinked.push(record);
            }
        }
        let incident = conflict_journal::incident_id(commit, &host, "loss");
        let ts = timestamp();
        events.extend(journal.open(linked, &incident, &host, &ts));
        events.extend(journal.remove(unlinked, &incident, &host, &ts));
    }
    if !events.is_empty() {
        conflict_journal::append(vault, &host, &events)
            .map_err(|error| journal_error(&error))?;
    }
    Ok(own_journal(vault, &host))
}

/// The task line alone, for a task the outline does not see as one.
fn bare_block(loss: &TaskLossRecord, text: &str) -> TaskBlock {
    let line = text.lines().position(|line| line.trim() == loss.task);
    TaskBlock {
        id: Some(loss.id.clone()),
        title: loss.task.clone(),
        excerpt: Excerpt {
            line: line.map_or(1, |line| line + 1),
            text: loss.task.clone(),
        },
        anchor: Anchor::default(),
        lines: vec![loss.task.clone()],
        parent: None,
    }
}

/// Answer every open change the vault has again, before the notes that have
/// it are committed. The answer goes out with them, so a later edit does not
/// bring the conflict back.
pub(super) fn save_fixes(
    vault: &Path,
    child_env: &ChildEnv,
    dry_run: bool,
    styler: &Styler,
    changed: &[StatusEntry],
) -> Result<Option<PathBuf>, CycleError> {
    let standing = conflicts::standing(vault, child_env)
        .map_err(|error| journal_error(&error))?;
    for warning in &standing.ledger.warnings {
        warn(styler, warning);
    }
    let changed = changed
        .iter()
        .map(|entry| display_path(&entry.path))
        .collect::<BTreeSet<_>>();
    let returned =
        conflicts::returned(&standing.ledger, vault, child_env, &changed);
    let fixed = standing.fixed.iter().chain(&returned).collect::<Vec<_>>();
    if fixed.is_empty() {
        return Ok(None);
    }
    if dry_run {
        for change in fixed {
            warn(
                styler,
                &format!(
                    "would close {} \"{}\": it is in the vault again",
                    change.opened.id, change.opened.record.title
                ),
            );
        }
        return Ok(None);
    }
    let host = hostname_slug();
    let ts = timestamp();
    let replies = fixed
        .into_iter()
        .map(|change| {
            Reply::answered(&change.opened.id, &change.heads, FIXED, &host, &ts)
        })
        .collect::<Vec<_>>();
    conflict_journal::append(vault, &host, &replies)
        .map_err(|error| journal_error(&error))?;
    Ok(own_journal(vault, &host))
}

/// Whether Git does not know a journal or a stream of the note queue, which
/// `git status` never says about an ignored one.
pub(super) fn has_untracked_journal(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<bool, CycleError> {
    Ok(!untracked_journals(vault, child_env)?.is_empty())
}

fn untracked_journals(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Vec<String>, CycleError> {
    let mut files = journal_files(vault, CONFLICTS)?;
    files.extend(journal_files(vault, NOTE_QUEUE)?);
    if files.is_empty() {
        return Ok(files);
    }
    let output = git_output(
        vault,
        child_env,
        ["ls-files", "-z", "--", CONFLICTS.dir, NOTE_QUEUE.dir],
    )?;
    if !output.status.success() {
        return Err(CycleError::from_output("git ls-files", output));
    }
    let tracked = output
        .stdout
        .split(|byte| *byte == 0)
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect::<BTreeSet<_>>();
    files.retain(|path| !tracked.contains(path));
    Ok(files)
}

/// Journals and the copies they name that Git would leave behind because the
/// vault ignores them. An event can come from a crash or from another command,
/// so this looks at the files and not at what this cycle wrote.
pub(super) fn unstaged_records(
    vault: &Path,
    child_env: &ChildEnv,
) -> Result<Vec<PathBuf>, CycleError> {
    let mut paths = untracked_journals(vault, child_env)?
        .into_iter()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    for journal in journal_files(vault, CONFLICTS)? {
        let bytes = fs::read(vault.join(&journal)).map_err(|error| {
            CycleError::fatal(format!("{journal}: {error}"))
        })?;
        let head = committed(vault, child_env, "HEAD", &journal)?;
        if head == bytes {
            continue;
        }
        let old = head.split(|byte| *byte == b'\n').collect::<BTreeSet<_>>();
        for (entry, line) in conflict_journal::read_entries(&journal, &bytes).0
        {
            let Entry::Change(change) = entry else {
                continue;
            };
            let Some(copy) = change.record.copy.map(PathBuf::from) else {
                continue;
            };
            if !old.contains(line)
                && copy.starts_with(super::CONFLICTS_DIR)
                && vault.join(&copy).is_file()
                && !path_is_tracked(vault, child_env, &copy)?
            {
                paths.push(copy);
            }
        }
    }
    Ok(paths)
}

/// What to say about open changes now. A change this machine has not named
/// yet is named at once; after that, everything open every two hours.
/// `stall` is what keeps queued changes from being made here, with a key that
/// stands for it in the reminder.
pub(super) fn notice(
    items: &[Item],
    stall: Option<(&str, String)>,
    last: Option<&Reminder>,
    now: &str,
) -> Notice {
    if items.is_empty() && stall.is_none() {
        return Notice {
            body: None,
            reminder: None,
        };
    }
    let known = last.map(|last| last.ids.as_slice()).unwrap_or_default();
    let new = items
        .iter()
        .filter(|item| !known.contains(&item.id))
        .collect::<Vec<_>>();
    let is_due = last.is_none_or(|last| {
        let time = |text: &str| DateTime::parse_from_rfc3339(text).ok();
        match (time(&last.sent_at), time(now)) {
            // A clock that was set back must not silence the alarm.
            (Some(sent), Some(now)) => now < sent || now - sent >= REMIND_AFTER,
            _ => true,
        }
    });
    let is_stall_new = stall
        .as_ref()
        .is_some_and(|(key, _)| !known.iter().any(|known| known == key));
    let mut parts = Vec::new();
    if !new.is_empty() {
        parts.push(sentence(&new));
    } else if is_due && !is_stall_new && !items.is_empty() {
        let all = items.iter().collect::<Vec<_>>();
        parts.push(format!("Still open: {}", sentence(&all)));
    }
    if let Some((_, problem)) = &stall
        && (is_stall_new || (is_due && new.is_empty()))
    {
        parts.push(format!("Queued changes are not being made: {problem}."));
    }
    let body = (!parts.is_empty()).then(|| parts.join(" "));
    let sent_at = match (&body, last) {
        (None, Some(last)) => last.sent_at.clone(),
        _ => now.to_string(),
    };
    Notice {
        body,
        reminder: Some(Reminder {
            sent_at,
            ids: items
                .iter()
                .map(|item| item.id.clone())
                .chain(stall.map(|(key, _)| key.to_string()))
                .collect(),
        }),
    }
}

fn sentence(items: &[&Item]) -> String {
    let what = match items {
        [item] => {
            let name = note_name(&item.path);
            let quoted = |title: &str| format!("\"{}\"", short(title));
            let title = quoted(&item.title);
            // A line under a task says little without the task.
            let of = match &item.parent {
                Some(parent) if item.unit != Some(BlockUnit::Task) => {
                    format!("under {}", quoted(parent))
                }
                _ => format!("to {title}"),
            };
            match (item.kind, item.cause.as_str()) {
                (Kind::Queue, _) if item.unit.is_none() => {
                    format!("{} could not be made.", item.title)
                }
                (Kind::Queue, _) => {
                    format!("A queued change {of} in {name} could not be made.")
                }
                (Kind::File, "clobber") => {
                    format!("Sync set aside text that overwrote {name}.")
                }
                (Kind::File, INTERRUPTED) => {
                    format!(
                        "Sync set aside text typed into {name} during a merge."
                    )
                }
                (Kind::File, _) => {
                    format!("Sync set aside one version of {name}.")
                }
                (_, "task_loss") => {
                    format!("{title} is gone from {name} but still linked.")
                }
                (Kind::Edit, _) => {
                    format!("Sync set aside an edit {of} in {name}.")
                }
                (Kind::Deletion, _) => {
                    format!("Sync set aside a deletion {of} in {name}.")
                }
                _ => format!("Sync set aside {title} in {name}."),
            }
        }
        many => {
            let notes =
                many.iter().map(|item| &item.path).collect::<BTreeSet<_>>();
            let place = match notes.iter().next() {
                Some(only) if notes.len() == 1 => note_name(only).to_string(),
                _ => format!("{} notes", notes.len()),
            };
            format!("{} changes are set aside in {place}.", many.len())
        }
    };
    format!("{what} Press ]c in Obsidian.")
}

fn short(title: &str) -> String {
    if title.chars().count() <= TITLE_WIDTH {
        return title.to_string();
    }
    let start = title.chars().take(TITLE_WIDTH - 1).collect::<String>();
    format!("{}…", start.trim_end())
}

/// Everything this cycle has to say, in one notification at most.
pub(super) fn cycle_notice(
    vault: &Path,
    child_env: &ChildEnv,
    styler: &Styler,
    status: &StatusRecord,
) -> Notice {
    let quiet = Notice {
        body: None,
        reminder: status.conflict_reminder.clone(),
    };
    if !can_notify() {
        return quiet;
    }
    let mut notice = match conflicts::standing(vault, child_env) {
        Ok(standing) => notice(
            &standing.items,
            super::queue::stall(
                vault,
                child_env,
                status.note_queue_error.as_ref(),
            ),
            status.conflict_reminder.as_ref(),
            &super::now_rfc3339(),
        ),
        Err(error) => {
            warn(
                styler,
                &format!("cannot read the conflict journal: {error}"),
            );
            quiet
        }
    };
    let mut parts = notice.body.take().into_iter().collect::<Vec<_>>();
    match status.refilled.as_slice() {
        [] => {}
        [only] => {
            parts.push(format!("Restored emptied {}.", note_name(only)));
        }
        many => {
            parts.push(format!("Restored {} emptied notes.", many.len()));
        }
    }
    notice.body = (!parts.is_empty()).then(|| parts.join(" "));
    notice
}

/// Whether a notification would reach anybody. Where none can, the reminder
/// clock stays as it is, so turning notifications on is not met by silence.
pub(super) fn can_notify() -> bool {
    desktop_notify::notifications_enabled()
        && desktop_notify::notification_command(
            desktop_notify::VAULT_SYNC_TITLE,
            "",
        )
        .is_some()
}

pub(super) fn send(notice: &Notice) {
    if let Some(body) = &notice.body {
        desktop_notify::send_notification(
            desktop_notify::VAULT_SYNC_TITLE,
            body,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: &str = "2026-12-22T12:00:00-05:00";

    fn item(id: &str, path: &str, title: &str) -> Item {
        serde_json::from_value(serde_json::json!({
            "id": id, "kind": "task", "change": "missing", "unit": "task",
            "cause": "merge", "label": "Lost task", "path": path,
            "title": title, "where": null, "parent": null, "line": null, "line_role": null,
            "at": NOON, "host": "athena", "from": "remote", "kept": "local",
            "note_revision": null, "copy": null, "inspect": null,
            "bulk_safe": false, "rows": [], "before": null, "current": null,
            "set_aside": null, "set_aside_where": null, "linked_from": [],
            "choices": [], "default": "keep", "reason": null,
        }))
        .expect("a whole item")
    }

    fn body(items: &[Item]) -> String {
        notice(items, None, None, NOON).body.expect("something new")
    }

    #[test]
    fn a_notice_names_the_change_its_note_and_the_key() {
        let task = item("cf-1", "garden.md", "Order seed trays");
        assert_eq!(
            body(std::slice::from_ref(&task)),
            "Sync set aside \"Order seed trays\" in garden. Press ]c in Obsidian."
        );
        let mut file = item("cf-2", "board.canvas", "board.canvas");
        file.kind = Kind::File;
        assert_eq!(
            body(std::slice::from_ref(&file)),
            "Sync set aside one version of board.canvas. Press ]c in Obsidian."
        );
        file.cause = "clobber".to_string();
        assert_eq!(
            body(std::slice::from_ref(&file)),
            "Sync set aside text that overwrote board.canvas. Press ]c in Obsidian."
        );
        file.cause = INTERRUPTED.to_string();
        assert_eq!(
            body(std::slice::from_ref(&file)),
            "Sync set aside text typed into board.canvas during a merge. Press ]c in Obsidian."
        );
        let mut lost = task.clone();
        lost.cause = "task_loss".to_string();
        assert_eq!(
            body(&[lost]),
            "\"Order seed trays\" is gone from garden but still linked. Press ]c in Obsidian."
        );
        let mut edit = item("cf-6", "garden.md", "Early");
        edit.kind = Kind::Edit;
        assert_eq!(
            body(std::slice::from_ref(&edit)),
            "Sync set aside an edit to \"Early\" in garden. Press ]c in Obsidian."
        );
        edit.unit = Some(BlockUnit::Item);
        edit.parent = Some("Water the beds".to_string());
        assert_eq!(
            body(std::slice::from_ref(&edit)),
            "Sync set aside an edit under \"Water the beds\" in garden. Press ]c in Obsidian."
        );
        edit.kind = Kind::Deletion;
        assert_eq!(
            body(&[edit]),
            "Sync set aside a deletion under \"Water the beds\" in garden. Press ]c in Obsidian."
        );
        let water = item("cf-3", "garden.md", "Water the beds");
        assert_eq!(
            body(&[task.clone(), water.clone()]),
            "2 changes are set aside in garden. Press ]c in Obsidian."
        );
        assert_eq!(
            body(&[task, water, item("cf-4", "shed.md", "Oil hinges")]),
            "3 changes are set aside in 2 notes. Press ]c in Obsidian."
        );
        let mut held = item("cf-7", "garden.md", "Water the beds");
        held.kind = Kind::Queue;
        held.cause = "queue".to_string();
        assert_eq!(
            body(std::slice::from_ref(&held)),
            "A queued change to \"Water the beds\" in garden could not be made. Press ]c in Obsidian."
        );
        held.unit = None;
        held.title = "A change from apollo".to_string();
        assert_eq!(
            body(&[held]),
            "A change from apollo could not be made. Press ]c in Obsidian."
        );
        let long = item("cf-5", "garden.md", &"é".repeat(80));
        assert!(body(&[long]).contains(&format!("\"{}…\"", "é".repeat(59))));
    }

    #[test]
    fn a_queue_that_stands_still_is_brought_up_like_a_conflict() {
        let stall = || Some(("note-queue-error", "the disk is full".into()));
        let first = notice(&[], stall(), None, NOON);
        let said = "Queued changes are not being made: the disk is full.";
        assert_eq!(first.body.as_deref(), Some(said));
        let sent = first.reminder.expect("it goes on");
        assert_eq!(sent.ids, ["note-queue-error"]);
        let later = "2026-12-22T12:10:00-05:00";
        assert_eq!(notice(&[], stall(), Some(&sent), later).body, None);

        // A conflict that opens meanwhile is named by itself.
        let open = [item("cf-1", "garden.md", "Order seed trays")];
        let both = notice(&open, stall(), Some(&sent), later);
        assert_eq!(both.body, Some(sentence(&[&open[0]])));
        let sent = both.reminder.expect("two are open");
        let due =
            notice(&open, stall(), Some(&sent), "2026-12-22T15:00:00-05:00");
        assert_eq!(
            due.body,
            Some(format!("Still open: {} {said}", sentence(&[&open[0]])))
        );
        assert!(notice(&[], None, Some(&sent), later).reminder.is_none());
    }

    #[test]
    fn only_a_journal_that_exists_is_staged() {
        let vault = tempfile::tempdir().unwrap();
        assert_eq!(own_journal(vault.path(), "mac"), None);
        let path = Path::new("_conflicts/journal/mac.jsonl");
        fs::create_dir_all(vault.path().join(CONFLICTS.dir)).unwrap();
        fs::write(vault.path().join(path), "").unwrap();
        assert_eq!(own_journal(vault.path(), "mac").as_deref(), Some(path));
    }

    #[test]
    fn an_open_conflict_is_brought_up_again_every_two_hours() {
        let first = item("cf-1", "garden.md", "Order seed trays");
        let second = item("cf-2", "shed.md", "Oil hinges");
        let open = [first.clone()];
        let sent = notice(&open, None, None, NOON)
            .reminder
            .expect("one is open");
        assert_eq!(sent.sent_at, NOON);

        let early =
            notice(&open, None, Some(&sent), "2026-12-22T13:59:59-05:00");
        assert_eq!(early.body, None);
        assert_eq!(early.reminder.as_ref(), Some(&sent), "the clock runs on");

        // The same moment as 14:00 in New York.
        let due = notice(&open, None, Some(&sent), "2026-12-22T19:00:00Z");
        assert_eq!(
            due.body.as_deref(),
            Some("Still open: Sync set aside \"Order seed trays\" in garden. Press ]c in Obsidian.")
        );

        // A new one is named by itself and starts the clock again.
        let both = [first, second];
        let new = notice(&both, None, Some(&sent), "2026-12-22T12:05:00-05:00");
        assert_eq!(
            new.body.as_deref(),
            Some(
                "Sync set aside \"Oil hinges\" in shed. Press ]c in Obsidian."
            )
        );
        let new = new.reminder.expect("two are open");
        assert_eq!(new.sent_at, "2026-12-22T12:05:00-05:00");
        assert_eq!(new.ids, ["cf-1", "cf-2"]);

        let back = notice(&both, None, Some(&new), "2026-12-21T09:00:00-05:00");
        assert!(back.body.is_some(), "a clock set back is not silence");

        let none = notice(&[], None, Some(&new), NOON);
        assert_eq!((none.body, none.reminder), (None, None));
    }
}
