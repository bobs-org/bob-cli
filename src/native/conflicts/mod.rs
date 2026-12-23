//! Changes vault sync set aside, and tasks an edit lost, until each one is
//! back or answered (`docs/conflicts.md`).
//!
//! `vault_sync` records them in the conflict journal. This module reads the
//! journals of all hosts back ([`fold`]), checks what the vault says today
//! ([`evidence`]), and describes what is still open to people and clients
//! ([`report`], [`cli`]). It never writes.

use std::{collections::BTreeSet, fs, io, path::Path};

use super::{
    ob::ChildEnv,
    pref_journal,
    vault_sync::{self, SyncHealth},
};

pub(crate) mod cli;
mod evidence;
mod fold;
mod report;

pub(super) use evidence::Evidence;
pub(super) use fold::{read, Change, Ledger, State};
pub(super) use report::{note_name, Item, Kind};

use report::{Counts, Report, SCHEMA_VERSION};

/// The journals, with every open change checked against the vault.
pub(super) struct Standing {
    pub(super) ledger: Ledger,
    pub(super) warnings: Vec<String>,
    /// Open changes the vault does not have, as they are reported.
    pub(super) items: Vec<Item>,
    /// Open changes the vault has again. Sync answers them for good.
    pub(super) fixed: Vec<Change>,
}

/// Read the journals, and look at the vault only when something is open.
pub(super) fn standing(
    vault: &Path,
    child_env: &ChildEnv,
) -> io::Result<Standing> {
    let ledger = fold::read(vault)?;
    let mut warnings = ledger.warnings.clone();
    let open = ledger
        .changes
        .iter()
        .filter(|change| change.state != State::Answered)
        .collect::<Vec<_>>();
    let mut items = Vec::new();
    let mut fixed = Vec::new();
    if !open.is_empty() {
        let evidence = Evidence::gather(
            vault,
            child_env,
            open.iter().map(|change| &change.opened.record),
        );
        for change in open {
            // Two people disagreeing is for a person to settle, even when
            // one of the answers is what the note says.
            if change.state == State::Open
                && evidence.is_settled(&change.opened.record)
            {
                if evidence.is_merged(&change.opened.record) {
                    fixed.push(change.clone());
                }
            } else {
                items.push(report::item(vault, &evidence, change));
            }
        }
        warnings.extend(evidence.warnings);
    }
    report::sort(&mut items);
    Ok(Standing {
        ledger,
        warnings,
        items,
        fixed,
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
    let standing = standing(vault, child_env)?;
    let candidates = recently_removed(&standing.ledger);
    let mut warnings = standing.warnings;
    let mut removed = Vec::new();
    let mut count = candidates.len();
    if with_removed && !candidates.is_empty() {
        let evidence = Evidence::gather(
            vault,
            child_env,
            candidates.iter().map(|change| &change.opened.record),
        );
        removed = candidates
            .into_iter()
            .filter(|change| !evidence.is_settled(&change.opened.record))
            .map(|change| report::removed_item(vault, &evidence, change))
            .collect();
        report::sort(&mut removed);
        count = removed.len();
        warnings.extend(evidence.warnings);
    }
    Ok(Report {
        ok: true,
        schema_version: SCHEMA_VERSION,
        counts: Counts::of(&standing.items, count),
        sync,
        revision: report::revision(&standing.items, &removed),
        undo: None,
        items: standing.items,
        removed,
        warnings,
    })
}
