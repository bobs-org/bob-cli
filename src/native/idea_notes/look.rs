//! The vault as `bob ideas` sees it: every note read once, and the plan that
//! follows from it. Reads only.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use super::{
    display,
    place::{Half, Rules},
    plan::{Plan, Planner},
};
use crate::native::{
    capture::CaptureError,
    collect_done::link_repair_markdown_files,
    config::{self, PriorityProperty},
    host_catalog::ReadDependencies,
    intentions::fields::canonical_subject,
    lane_facts::check_reads,
    periods::note::carry_rewrite_digests,
    task_settle::{settle_plan_notes, SettleContext},
    task_status_hooks_write::InputSnapshot,
    vault_rewrite::TxnFailure,
};

pub(super) type Notes = BTreeMap<PathBuf, String>;

fn io_failure(message: String) -> TxnFailure {
    TxnFailure::new("io", message, Some("nothing was changed"))
}

/// Every note a link can come from or go to, the archive included.
pub(super) fn read_notes(vault: &Path) -> Result<Notes, TxnFailure> {
    let files = link_repair_markdown_files(vault).map_err(|error| {
        io_failure(format!("could not scan {}: {error}", vault.display()))
    })?;
    files
        .into_iter()
        .map(|file| {
            let note = file.strip_prefix(vault).unwrap_or(&file).to_path_buf();
            let text = fs::read_to_string(&file).map_err(|error| {
                io_failure(format!(
                    "could not read {}: {error}",
                    display(&note)
                ))
            })?;
            Ok((note, text))
        })
        .collect()
}

pub(super) fn priorities() -> Result<PriorityProperty, TxnFailure> {
    config::load_priority_property(&config::config_path()).map_err(|error| {
        TxnFailure::new(
            "config",
            format!("could not read the priority levels: {error}"),
            Some("set BOB_CONFIG_FILE or run 'chezmoi apply ~/.config/bob/config.yml'"),
        )
    })
}

/// One reading of the vault.
pub(super) struct Look {
    pub(super) notes: Notes,
    pub(super) plan: Plan,
    /// The labels of the priority levels, in order.
    pub(super) labels: Vec<String>,
    /// Files outside the notes that the plan depends on.
    reads: Vec<InputSnapshot>,
}

impl Look {
    pub(super) fn take(
        vault: &Path,
        too_fresh: &dyn Fn(&Path) -> bool,
    ) -> Result<Self, TxnFailure> {
        let notes = read_notes(vault)?;
        // A vault without pairs needs no config and no settings.
        if !notes
            .values()
            .any(|text| super::mentions_idea_notes(text.as_bytes()))
        {
            return Ok(Self {
                notes,
                plan: Plan::default(),
                labels: Vec::new(),
                reads: Vec::new(),
            });
        }
        let priority = priorities()?;
        let labels: Vec<String> = priority
            .levels()
            .iter()
            .map(|level| level.label().to_string())
            .collect();
        let context = SettleContext::for_vault(vault);
        let rules = Rules {
            today: context.today(),
            priority: &priority,
        };
        // Without a readable config no task is a question, as everywhere else.
        let cfg = config::load_plan_config(&config::config_path())
            .unwrap_or_default();
        let mut plan = Planner {
            place: &|half: Half, line: &str| rules.place(half, line),
            labels: &labels,
            schedules: &|text: &str| context.settle_schedules(text),
            cfg: &cfg,
            only: None,
            too_fresh,
        }
        .plan(&notes);
        let reads = finish(vault, &notes, &mut plan)?;
        Ok(Self {
            notes,
            plan,
            labels,
            reads,
        })
    }

    /// Refuse when anything the plan was made from has changed.
    pub(super) fn check(&self, vault: &Path) -> Result<(), TxnFailure> {
        let stale = |message: String| {
            TxnFailure::new(
                "stale_note",
                message,
                Some("the next run tries again"),
            )
        };
        let changed = |error: CaptureError| stale(error.message);
        let mut notes = ReadDependencies::default();
        for (note, text) in &self.notes {
            notes.insert(note.clone(), Some(text.clone()));
        }
        notes.validate(vault).map_err(changed)?;
        check_reads(&self.reads).map_err(changed)?;
        let files = link_repair_markdown_files(vault).map_err(|error| {
            io_failure(format!("could not scan {}: {error}", vault.display()))
        })?;
        let new = files.iter().find_map(|file| {
            let note = file.strip_prefix(vault).unwrap_or(file);
            (!self.notes.contains_key(note)).then(|| display(note))
        });
        match new {
            Some(note) => Err(stale(format!("{note} appeared after planning"))),
            None => Ok(()),
        }
    }
}

/// Settle the planned notes as reconcile would, which puts the lane groups of
/// the main note in order, and keep review drafts recognizable as drafts.
fn finish(
    vault: &Path,
    notes: &Notes,
    plan: &mut Plan,
) -> Result<Vec<InputSnapshot>, TxnFailure> {
    if plan.files.is_empty() {
        return Ok(Vec::new());
    }
    let (settled, reads) = settle_plan_notes(vault, &plan.files);
    plan.files = settled.notes;
    for (note, text) in &mut plan.files {
        let before = notes.get(note).map_or("", String::as_str);
        *text = carry_rewrite_digests(
            before,
            text,
            canonical_subject(&display(note)),
        )
        .map_err(|error| {
            TxnFailure::new(
                error.code,
                format!(
                    "could not carry draft digests in {}: {}",
                    display(note),
                    error.message
                ),
                None::<String>,
            )
        })?;
    }
    plan.files
        .retain(|note, text| notes.get(note) != Some(text));
    Ok(reads)
}
