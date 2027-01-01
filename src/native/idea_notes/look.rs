//! The vault as `bob ideas` sees it: every note read once, and the plan that
//! follows from it. Reads only.

use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use super::{
    display,
    place::{Half, Place, Rules},
    plan::{Plan, Planner},
    switch::Switch,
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

/// What to plan for.
pub(super) struct Ask<'a> {
    /// Plan only the pair of this owner.
    pub(super) only: Option<&'a Path>,
    /// Text that stands in for what is on disk, or that is not there yet.
    pub(super) staged: Notes,
    /// Every task goes home, parked ones too.
    pub(super) closes: bool,
    /// Whether a note changed too recently to be touched.
    pub(super) too_fresh: &'a dyn Fn(&Path) -> bool,
}

/// What is left to do to a plan once every task has its place. Gets the notes
/// as they were planned, and the labels of the priority levels.
pub(super) type Complete<'a> =
    &'a dyn Fn(&mut Plan, &Notes, &[String]) -> Result<(), TxnFailure>;

/// One reading of the vault.
pub(super) struct Look {
    /// As they are on disk.
    pub(super) notes: Notes,
    pub(super) plan: Plan,
    /// The labels of the priority levels, in order.
    pub(super) labels: Vec<String>,
    /// What `enable` or `disable` does besides moving tasks.
    pub(super) switch: Option<Switch>,
    /// Files outside the notes that the plan depends on.
    reads: Vec<InputSnapshot>,
}

impl Look {
    pub(super) fn take(
        vault: &Path,
        too_fresh: &dyn Fn(&Path) -> bool,
    ) -> Result<Self, TxnFailure> {
        let ask = Ask {
            only: None,
            staged: Notes::new(),
            closes: false,
            too_fresh,
        };
        Self::plan(vault, read_notes(vault)?, ask, &|_, _, _| Ok(()))
    }

    pub(super) fn plan(
        vault: &Path,
        notes: Notes,
        ask: Ask<'_>,
        complete: Complete<'_>,
    ) -> Result<Self, TxnFailure> {
        // A vault without pairs needs no config and no settings.
        if ask.staged.is_empty()
            && !notes
                .values()
                .any(|text| super::mentions_idea_notes(text.as_bytes()))
        {
            return Ok(Self {
                notes,
                plan: Plan::default(),
                labels: Vec::new(),
                switch: None,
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
        let planned = if ask.staged.is_empty() {
            Cow::Borrowed(&notes)
        } else {
            let mut planned = notes.clone();
            planned.extend(ask.staged.clone());
            Cow::Owned(planned)
        };
        let mut plan = Planner {
            place: &|half: Half, line: &str| {
                if ask.closes {
                    Place::MainNote
                } else {
                    rules.place(half, line)
                }
            },
            labels: &labels,
            schedules: &|text: &str| context.settle_schedules(text),
            cfg: &cfg,
            only: ask.only,
            too_fresh: ask.too_fresh,
        }
        .plan(&planned);
        plan.closes = ask.closes;
        for (note, text) in ask.staged {
            plan.files.entry(note).or_insert(text);
        }
        complete(&mut plan, &planned, &labels)?;
        let reads = finish(vault, &notes, &mut plan)?;
        Ok(Self {
            plan,
            labels,
            switch: None,
            reads,
            notes,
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
