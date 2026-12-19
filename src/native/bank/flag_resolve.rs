//! Read-time flagged-bank-row task resolution.
//!
//! Bank rows carry `[[<target>#^<id>|⚑]]` links naming an ordinary task.
//! The bank notes themselves are never rewritten when that task closes:
//! `list`, `report`, and `check` resolve each distinct target note with
//! strictly bounded reads and derive active `flagged` state at read time.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{grammar::parse_flag_link, model::BankRow};
use crate::native::{note_tasks, vault_links};

/// One resolved `|⚑` flag link on a bank row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowFlagTask {
    pub(crate) target: String,
    pub(crate) path: String,
    pub(crate) id: String,
    pub(crate) status: String,
    pub(crate) title: String,
}

impl RowFlagTask {
    pub(crate) fn is_active(&self) -> bool {
        matches!(self.status.as_str(), "open" | "missing")
    }

    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "target": self.target,
            "path": self.path,
            "id": self.id,
            "status": self.status,
            "title": self.title,
        })
    }
}

/// Active flagged state: a bare `⚑`/`!!` token, or any open or missing flag
/// task. Done and cancelled tasks clear automatically with zero writes.
pub(crate) fn is_active_flag(bare: bool, tasks: &[RowFlagTask]) -> bool {
    bare || tasks.iter().any(RowFlagTask::is_active)
}

/// Resolve every distinct `|⚑` target referenced by `rows` and attach
/// `flag_tasks` in place, recomputing active `flagged`.
///
/// Bounded reads only: one direct file probe per distinct target, one
/// basename-index build at most (only when a slash-free target misses its
/// direct `<target>.md`), and one content read per resolved note. Never a
/// vault-wide content scan.
pub(crate) fn attach_flag_tasks(vault: &Path, rows: &mut [BankRow]) {
    let wanted: BTreeSet<(String, String)> = rows
        .iter()
        .flat_map(|row| {
            row.links.iter().filter_map(|link| {
                parse_flag_link(link).map(|flag| (flag.target, flag.block_id))
            })
        })
        .collect();
    if wanted.is_empty() {
        for row in rows.iter_mut() {
            row.flag_tasks = Vec::new();
        }
        return;
    }
    let targets: BTreeSet<String> =
        wanted.iter().map(|(target, _)| target.clone()).collect();
    let resolver = vault_links::VaultLinkResolver::new(vault);
    let settings = note_tasks::read_settings(vault);
    let mut scans: BTreeMap<
        String,
        Option<(String, note_tasks::NoteTaskScan)>,
    > = BTreeMap::new();
    for target in &targets {
        let resolved = resolve_target(vault, &resolver, target);
        let entry = match resolved {
            Some(relative) => {
                let path = vault.join(&relative);
                match std::fs::read_to_string(&path) {
                    Ok(contents) => {
                        let scan = note_tasks::scan(&contents, &settings);
                        Some((relative.to_string_lossy().into_owned(), scan))
                    }
                    Err(_) => None,
                }
            }
            None => None,
        };
        scans.insert(target.clone(), entry);
    }
    let mut resolved_tasks: BTreeMap<(String, String), RowFlagTask> =
        BTreeMap::new();
    for (target, id) in &wanted {
        let task =
            match scans.get(target.as_str()).and_then(|entry| entry.as_ref()) {
                Some((path, scan)) => match scan.by_block_id(id) {
                    note_tasks::BlockIdLookup::Found(found) => RowFlagTask {
                        target: target.clone(),
                        path: path.clone(),
                        id: id.clone(),
                        status: status_of(found).to_owned(),
                        title: found.description.clone(),
                    },
                    note_tasks::BlockIdLookup::NotATask { .. }
                    | note_tasks::BlockIdLookup::Duplicate(_)
                    | note_tasks::BlockIdLookup::Missing => RowFlagTask {
                        target: target.clone(),
                        path: path.clone(),
                        id: id.clone(),
                        status: "missing".to_owned(),
                        title: String::new(),
                    },
                },
                None => RowFlagTask {
                    target: target.clone(),
                    path: attempted_path(target),
                    id: id.clone(),
                    status: "missing".to_owned(),
                    title: String::new(),
                },
            };
        resolved_tasks.insert((target.clone(), id.clone()), task);
    }
    for row in rows.iter_mut() {
        let bare = row.flagged;
        let mut tasks = Vec::new();
        for link in &row.links {
            if let Some(flag) = parse_flag_link(link)
                && let Some(task) =
                    resolved_tasks.get(&(flag.target, flag.block_id))
            {
                tasks.push(task.clone());
            }
        }
        row.flagged = is_active_flag(bare, &tasks);
        row.flag_tasks = tasks;
    }
}

/// Resolve one flag target to a vault-relative note path.
///
/// A direct vault-relative `<target>.md` probe covers both active notes
/// (`kelly.md`) and archived notes (`done/kelly_done.md`). Stem fallback
/// applies only when `<target>` has no `/` and the direct probe misses.
fn resolve_target(
    vault: &Path,
    resolver: &vault_links::VaultLinkResolver,
    target: &str,
) -> Option<PathBuf> {
    if target.contains('/') {
        let candidate = target_to_path(target);
        if vault.join(&candidate).is_file() {
            Some(candidate)
        } else {
            None
        }
    } else {
        match resolver.resolve(Path::new("bank.md"), target) {
            vault_links::LinkResolution::Found(path) => Some(path),
            vault_links::LinkResolution::Ambiguous
            | vault_links::LinkResolution::Missing => None,
        }
    }
}

fn target_to_path(target: &str) -> PathBuf {
    if target.ends_with(".md") {
        PathBuf::from(target)
    } else {
        PathBuf::from(format!("{target}.md"))
    }
}

fn attempted_path(target: &str) -> String {
    target_to_path(target).to_string_lossy().into_owned()
}

fn status_of(task: &note_tasks::NoteTask) -> &'static str {
    match task.status_symbol {
        'x' | 'X' => "done",
        '-' => "cancelled",
        ' ' | '*' | '/' | '?' => "open",
        _ => {
            if task.status_type.is_open() {
                "open"
            } else {
                match task.status_type {
                    note_tasks::TaskStatusType::Done => "done",
                    note_tasks::TaskStatusType::Cancelled => "cancelled",
                    _ => "open",
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag_task(status: &str) -> RowFlagTask {
        RowFlagTask {
            target: "kelly".to_owned(),
            path: "kelly.md".to_owned(),
            id: "flag-12345678".to_owned(),
            status: status.to_owned(),
            title: "Probe".to_owned(),
        }
    }

    #[test]
    fn active_flag_covers_bare_open_and_missing_only() {
        assert!(is_active_flag(true, &[]));
        assert!(is_active_flag(false, &[flag_task("open")]));
        assert!(is_active_flag(false, &[flag_task("missing")]));
        assert!(!is_active_flag(false, &[]));
        assert!(!is_active_flag(false, &[flag_task("done")]));
        assert!(!is_active_flag(false, &[flag_task("cancelled")]));
        assert!(!is_active_flag(
            false,
            &[flag_task("done"), flag_task("cancelled")]
        ));
        assert!(is_active_flag(
            false,
            &[flag_task("done"), flag_task("open")]
        ));
    }
}
