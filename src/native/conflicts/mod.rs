//! Changes vault sync set aside, and tasks an edit lost, until each one is
//! back or answered (`docs/conflicts.md`).
//!
//! `vault_sync` records them in the conflict journal. This module reads the
//! journals of all hosts back ([`fold`]), checks what the vault says today
//! ([`evidence`]), and describes what is still open to people and clients
//! ([`report`], [`cli`]). [`apply`] works out what making a change would do,
//! and [`answer`] is the only part that writes.

use std::{collections::BTreeSet, fs, io, path::Path};

use super::{
    note_queue::{Queue, Streams},
    ob::ChildEnv,
    pref_journal,
    vault_sync::{self, SyncHealth},
};

mod answer;
mod apply;
pub(crate) mod cli;
mod evidence;
mod fold;
mod report;

pub(super) use evidence::Evidence;
pub(super) use fold::{read, Change, Ledger, State};
pub(super) use report::{note_name, Item, Kind};

use report::{Counts, Report, Undo, SCHEMA_VERSION};

/// The journals, with every open change checked against the vault.
pub(super) struct Standing {
    pub(super) ledger: Ledger,
    /// Open changes the vault does not have, as they are reported.
    pub(super) items: Vec<Item>,
    /// Open changes the vault has again. Sync answers them for good.
    pub(super) fixed: Vec<Change>,
}

/// Everything the journals and the vault say about what is open right now.
struct Survey<'a> {
    ledger: Ledger,
    evidence: Evidence<'a>,
    /// Empty unless a queued change is among the open ones.
    queue: Queue,
    warnings: Vec<String>,
    /// Open changes the vault does not have, and how each is reported.
    open: Vec<Change>,
    items: Vec<Item>,
    /// Open changes the vault has again.
    fixed: Vec<Change>,
    /// Recently removed tasks, in the same way. Empty unless asked for.
    taken: Vec<Change>,
    removed: Vec<Item>,
}

impl Survey<'_> {
    fn find(&self, id: &str) -> Option<(&Item, &Change)> {
        let item = self
            .items
            .iter()
            .chain(&self.removed)
            .find(|item| item.id == id)?;
        let change = self
            .open
            .iter()
            .chain(&self.taken)
            .find(|change| change.opened.id == id)?;
        Some((item, change))
    }
}

/// Read the journals, and look at the vault only when something is open.
fn survey<'a>(
    vault: &'a Path,
    child_env: &'a ChildEnv,
    with_removed: bool,
) -> io::Result<Survey<'a>> {
    let ledger = fold::read(vault)?;
    let mut warnings = ledger.warnings.clone();
    let open = ledger
        .changes
        .iter()
        .filter(|change| change.state != State::Answered)
        .cloned()
        .collect::<Vec<_>>();
    let mut taken = match with_removed {
        true => recently_removed(&ledger).into_iter().cloned().collect(),
        false => Vec::new(),
    };
    let evidence = Evidence::gather(
        vault,
        child_env,
        open.iter()
            .chain(&taken)
            .map(|change| &change.opened.record),
    );
    warnings.extend(evidence.warnings.iter().cloned());
    // Two people disagreeing is for a person to settle, even when one of the
    // answers is what the note says.
    let (settled, open) = open.into_iter().partition::<Vec<_>, _>(|change| {
        change.state == State::Open
            && evidence.is_settled(&change.opened.record)
    });
    let fixed = settled
        .into_iter()
        .filter(|change| evidence.is_merged(&change.opened.record))
        .collect();
    taken.retain(|change| !evidence.is_settled(&change.opened.record));
    let queue = match open.iter().any(is_queued) {
        true => read_queue(vault, &ledger)?,
        false => Queue::default(),
    };
    let mut items = open
        .iter()
        .map(|change| report::item(vault, &evidence, &queue, change))
        .collect::<Vec<_>>();
    report::sort(&mut items);
    let mut removed = taken
        .iter()
        .map(|change| report::removed_item(vault, &evidence, change))
        .collect::<Vec<_>>();
    report::sort(&mut removed);
    Ok(Survey {
        ledger,
        evidence,
        queue,
        warnings,
        open,
        items,
        fixed,
        taken,
        removed,
    })
}

fn is_queued(change: &Change) -> bool {
    change.opened.record.operation.is_some()
}

fn read_queue(vault: &Path, ledger: &Ledger) -> io::Result<Queue> {
    Ok(Queue::new(Streams::read(vault)?, ledger.changes.clone()))
}

/// Whether one of these was to be tried again and is in its note by now. The
/// answer that allowed it cannot be taken back any more.
fn is_made(
    vault: &Path,
    ledger: &Ledger,
    changes: &[&Change],
) -> io::Result<bool> {
    let mut queued = changes
        .iter()
        .filter_map(|change| change.opened.record.operation.as_deref())
        .peekable();
    if queued.peek().is_none() {
        return Ok(false);
    }
    let queue = read_queue(vault, ledger)?;
    Ok(queued.any(|id| queue.is_delivered(id)))
}

/// What sync and its notifications need to know.
pub(super) fn standing(
    vault: &Path,
    child_env: &ChildEnv,
) -> io::Result<Standing> {
    let survey = survey(vault, child_env, false)?;
    Ok(Standing {
        ledger: survey.ledger,
        items: survey.items,
        fixed: survey.fixed,
    })
}

/// Removed tasks that one of the `changed` notes has again. Looking only there
/// keeps the search off the whole vault in every cycle.
pub(super) fn returned(
    ledger: &Ledger,
    vault: &Path,
    child_env: &ChildEnv,
    changed: &BTreeSet<String>,
) -> Vec<Change> {
    let has_changed = |id: &str| {
        let anchor = format!("^{id}");
        changed
            .iter()
            .filter(|path| path.ends_with(".md"))
            .any(|path| {
                fs::read_to_string(vault.join(path))
                    .is_ok_and(|text| text.contains(&anchor))
            })
    };
    let candidates = recently_removed(ledger)
        .into_iter()
        .filter(|change| {
            let id = change.opened.record.block_id.as_deref();
            id.is_some_and(has_changed)
        })
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Vec::new();
    }
    let evidence = Evidence::gather(
        vault,
        child_env,
        candidates.iter().map(|change| &change.opened.record),
    );
    candidates
        .into_iter()
        .filter(|change| evidence.is_settled(&change.opened.record))
        .cloned()
        .collect()
}

/// Tasks somebody took out in the last two weeks and nobody put back.
fn recently_removed(ledger: &Ledger) -> Vec<&Change> {
    let now = pref_journal::event_timestamp();
    ledger
        .removed
        .iter()
        .filter(|change| change.state != State::Answered)
        .filter(|change| report::is_recent(change, now))
        .collect()
}

fn build_report(
    vault: &Path,
    child_env: &ChildEnv,
    with_removed: bool,
) -> io::Result<Report> {
    let sync: SyncHealth = vault_sync::health(vault);
    let survey = survey(vault, child_env, with_removed)?;
    let removed = match with_removed {
        true => survey.removed.len(),
        false => recently_removed(&survey.ledger).len(),
    };
    Ok(Report {
        ok: true,
        schema_version: SCHEMA_VERSION,
        counts: Counts::of(&survey.items, removed),
        sync,
        revision: report::revision(&survey.items, &survey.removed),
        undo: undo(vault, &survey.ledger)?,
        items: survey.items,
        removed: survey.removed,
        warnings: survey.warnings,
    })
}

/// The last answer of this machine, unless something was answered over it.
fn undo(vault: &Path, ledger: &Ledger) -> io::Result<Option<Undo>> {
    if ledger.applied.is_empty() {
        return Ok(None);
    }
    let Some(answer) = ledger.last_answer(&vault_sync::hostname_slug()) else {
        return Ok(None);
    };
    match ledger.answered_by(answer) {
        Some(changes) if !is_made(vault, ledger, &changes)? => {}
        _ => return Ok(None),
    }
    Ok(Some(Undo {
        receipt: answer.id.clone(),
        label: answer.label.clone(),
        at: answer.ts.clone(),
        ids: answer
            .changes
            .iter()
            .map(|settled| settled.id.clone())
            .collect(),
    }))
}
