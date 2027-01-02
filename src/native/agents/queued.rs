//! Dispatch writes that a server leaves to another machine
//! (`docs/vault-git-sync.md`, Note queue).
//!
//! `bob agents anchor`, `bind`, `refuse` and `place` each edit one task. They
//! plan that edit against the notes with everything queued already in them,
//! and this module gets it into the note: written now, or queued for the
//! enrolled machine together with the agent notes that belong to it. What a
//! command reports is the same either way, except that it says `queued`.
//!
//! A bind by hand is never queued. An agent runs it for itself, and its task
//! has to be there.

use std::fs;

use chrono::NaiveDateTime;

use super::{
    bind::{add_block_id, BindPlan, Pickup},
    links::agent_link_spans,
    refuse::RefusePlan,
    requests::{self, waiting, ResolvedTask, NOTE_QUEUE_PENDING},
    store::{clock_at, write_failed, AgentsError, AgentsVault},
};
use crate::native::{
    gmail::body::inert_single_line,
    note_queue::{
        dispatch::{
            task_at, AnchorTask, ClaimTask, PlaceTask, RefuseTask, Twin,
            TAKES_EDITS,
        },
        enqueue::{self, Draft, Enqueued, Route},
        operation::{self, Operation, PLACE_TASK},
        projection::Projection,
        Queue, State, Streams, Target,
    },
    note_tasks::{self, NoteTask, NoteTaskScan, NoteTaskSettings},
    ob,
    style::Styler,
    vault_block_merge,
    vault_rewrite::{self, FileChange},
    vault_sync::hostname_slug,
};

/// The enrolled machine has to be updated or enrolled before this server may
/// pick a machine.
pub(super) const NOTE_QUEUE_CANNOT_PLACE: &str = "note_queue_cannot_place";

/// Say in a report that its change is not in the note yet. Reports without
/// this are as they always were.
pub(super) fn mark_queued(report: &mut serde_json::Value, queued: bool) {
    if queued {
        report["queued"] = true.into();
    }
}

/// What a command prints below its report when the note is still to change.
pub(super) fn queued_text(queued: bool, styler: &Styler) -> String {
    if !queued {
        return String::new();
    }
    format!(
        "  {}\n",
        styler.dim("queued; the note changes when the enrolled machine syncs")
    )
}

/// The edit of one task that a command has planned.
pub(super) struct Edit<'a> {
    /// Vault-relative note.
    pub(super) path: &'a str,
    /// Zero-based line of the task, which no edit moves.
    pub(super) line: usize,
    /// The note with everything queued in it, before and after.
    pub(super) before: &'a str,
    pub(super) after: &'a str,
}

/// One change to queue for an edit.
pub(super) struct Step {
    /// What the change is about, so that two different ones differ.
    key: String,
    block: Option<String>,
    operation: Operation,
}

/// The task of an edit in one version of its note.
struct Version<'t> {
    text: &'t str,
    scan: NoteTaskScan,
    task: NoteTask,
    digest: String,
}

impl<'t> Version<'t> {
    fn new(
        edit: &Edit<'_>,
        text: &'t str,
        settings: &NoteTaskSettings,
        folder: &str,
    ) -> Result<Self, AgentsError> {
        let scan = note_tasks::scan(text, settings);
        let task = scan.task_at(edit.line).cloned().ok_or_else(|| {
            AgentsError::refused(
                "task_not_found",
                format!("no task on line {} of {}", edit.line + 1, edit.path),
            )
        })?;
        Ok(Self {
            digest: requests::intent_digest(text, &task, folder, &scan),
            text,
            scan,
            task,
        })
    }

    fn twin(&self) -> Twin {
        Twin::of(self.text, &self.scan, &self.task, &self.digest).unwrap_or(
            Twin {
                occurrence: 0,
                of: 1,
            },
        )
    }
}

impl Edit<'_> {
    fn block(
        &self,
        text: &str,
        settings: &NoteTaskSettings,
    ) -> Result<String, AgentsError> {
        task_at(text, self.line, settings)
            .map(|task| task.text)
            .ok_or_else(|| {
                AgentsError::io(
                    "io_error",
                    format!(
                        "the task on line {} of {} does not stand on its own, so its change cannot be queued",
                        self.line + 1,
                        self.path
                    ),
                )
            })
    }

    /// Give the task the block ID that a command has minted for it.
    pub(super) fn anchor(
        &self,
        settings: &NoteTaskSettings,
        folder: &str,
        id: &str,
    ) -> Result<Step, AgentsError> {
        let now = Version::new(self, self.before, settings, folder)?;
        let after = add_block_id(self.before, self.line, id);
        Ok(Step {
            key: format!("{}#^{id} {}", self.path, now.digest),
            block: Some(id.to_owned()),
            operation: Operation::AnchorTask(AnchorTask {
                before: self.block(self.before, settings)?,
                after: self.block(&after, settings)?,
                twin: now.twin(),
                intent_digest: now.digest,
            }),
        })
    }

    /// Show the refusal row of a plan under the task, or take it away.
    pub(super) fn refuse(
        &self,
        settings: &NoteTaskSettings,
        folder: &str,
        plan: &RefusePlan,
    ) -> Result<Step, AgentsError> {
        let now = Version::new(self, self.before, settings, folder)?;
        let block = now.task.block_id.clone();
        let twin = block.is_none().then(|| now.twin());
        let which = match (&block, twin) {
            (Some(id), _) => format!("#^{id}"),
            (None, twin) => format!(
                "@{} {}",
                now.digest,
                twin.map_or(0, |twin| twin.occurrence)
            ),
        };
        Ok(Step {
            key: format!(
                "{}{which} {}",
                self.path,
                plan.shown.as_deref().unwrap_or_default()
            ),
            block,
            operation: Operation::RefuseTask(RefuseTask {
                before: self.block(self.before, settings)?,
                after: self.block(self.after, settings)?,
                intent_digest: now.digest,
                twin,
                row: plan.shown.clone(),
            }),
        })
    }

    /// Write the machine that Bob picked for the task, which has an ID.
    pub(super) fn place(
        &self,
        settings: &NoteTaskSettings,
        folder: &str,
        block_id: &str,
        machine: &str,
    ) -> Result<Step, AgentsError> {
        let now = Version::new(self, self.before, settings, folder)?;
        Ok(Step {
            key: format!("{}#^{block_id} {}", self.path, now.digest),
            block: Some(block_id.to_owned()),
            operation: Operation::PlaceTask(PlaceTask {
                before: self.block(self.before, settings)?,
                after: self.block(self.after, settings)?,
                intent_digest: now.digest,
                machine: machine.to_owned(),
            }),
        })
    }

    /// Link the agent of a dispatch claim. A task without an ID gets that
    /// first, because a claim names its task by it.
    pub(super) fn claim(
        &self,
        settings: &NoteTaskSettings,
        folder: &str,
        plan: &BindPlan,
        request: &str,
        bead: &str,
    ) -> Result<Vec<Step>, AgentsError> {
        let report = &plan.report;
        let mut steps = Vec::new();
        let anchored = report
            .block_id_minted
            .then(|| add_block_id(self.before, self.line, &report.block_id));
        if anchored.is_some() {
            steps.push(self.anchor(settings, folder, &report.block_id)?);
        }
        // The line may have the link and only want for an ID.
        let Some(pickup) = &report.pickup else {
            return Ok(steps);
        };
        let before = anchored.as_deref().unwrap_or(self.before);
        let now = Version::new(self, before, settings, folder)?;
        let line = before.lines().nth(self.line).unwrap_or_default();
        steps.push(Step {
            key: request.to_owned(),
            block: Some(report.block_id.clone()),
            operation: Operation::ClaimTask(ClaimTask {
                version: TAKES_EDITS,
                before: self.block(before, settings)?,
                after: self.block(self.after, settings)?,
                intent_digest: now.digest,
                request: request.to_owned(),
                bead: bead.to_owned(),
                agent_note: report.note_path.clone(),
                link: report.link.clone(),
                replaces: agent_link_spans(line, folder)
                    .iter()
                    .map(|span| span.note_path().to_owned())
                    .collect(),
                pickup: pickup.clone(),
            }),
        });
        Ok(steps)
    }
}

/// How an edit gets into its note.
enum Way {
    /// Write the file, which holds the first text and gets the second.
    File(String, String),
    Queue,
}

impl AgentsVault {
    /// Carry out `edit`, and say whether it is only queued. Every step is
    /// queued with `files`, all of it or nothing. `install` writes the note
    /// and those files itself.
    ///
    /// The caller holds the vault lock since before it planned.
    pub(super) fn carry_out(
        &self,
        settings: &NoteTaskSettings,
        edit: &Edit<'_>,
        steps: Vec<Step>,
        files: Vec<FileChange>,
        now: NaiveDateTime,
        install: impl FnOnce(String, String) -> Result<(), AgentsError>,
    ) -> Result<bool, AgentsError> {
        match self.way(settings, edit, &steps)? {
            Way::File(before, after) => {
                install(before, after)?;
                Ok(false)
            }
            Way::Queue => {
                self.enqueue(edit.path, steps, files, now)?;
                Ok(true)
            }
        }
    }

    /// Refuse on a server whose enrolled machine cannot write a picked machine
    /// into a note. Every other dispatch write goes into the note directly
    /// then, but two machines must not both write this one.
    pub(super) fn check_can_queue_place(&self) -> Result<(), AgentsError> {
        let io = |message: String| AgentsError::io("io_error", message);
        let read;
        let streams = match self.queued.as_deref() {
            Some(queued) => &queued.queue.streams,
            None => {
                read = Streams::read(&self.root).map_err(|error| {
                    io(format!("cannot read the note queue: {error}"))
                })?;
                &read
            }
        };
        let host = hostname_slug();
        match enqueue::cannot_queue(&self.root, streams, &host, PLACE_TASK)
            .map_err(io)?
        {
            Some(problem) => {
                Err(AgentsError::refused(NOTE_QUEUE_CANNOT_PLACE, problem))
            }
            None => Ok(()),
        }
    }

    /// Whether something queued changes the task on this zero-based line.
    pub(super) fn is_queued(&self, path: &str, line: usize) -> bool {
        self.queued
            .as_deref()
            .is_some_and(|queued| queued.changes(path, line))
    }

    /// A task found among the notes with everything queued in them, as its
    /// file has it. A write must start from the file, or it would put queued
    /// changes in the note.
    pub(in crate::native) fn in_its_file(
        &self,
        found: &ResolvedTask,
        settings: &NoteTaskSettings,
    ) -> Result<ResolvedTask, AgentsError> {
        let path = requests::slash_path(&found.relative);
        let Some((file, line)) = self
            .queued
            .as_deref()
            .and_then(|queued| queued.in_file(&path, found.task.line_index))
        else {
            return Ok(found.clone());
        };
        let scan = note_tasks::scan(file, settings);
        let task = line
            .and_then(|line| scan.task_at(line).cloned())
            .ok_or_else(on_its_way)?;
        Ok(ResolvedTask {
            relative: found.relative.clone(),
            contents: file.to_owned(),
            task,
            scan,
            note_index: found.note_index.clone(),
        })
    }

    /// Refuse to give a task a block ID of its own while something queued is
    /// to give it one. `found` is the task with everything queued in its
    /// note, `in_file` the same task as its file has it.
    pub(in crate::native) fn check_no_id_queued(
        &self,
        found: &ResolvedTask,
        in_file: &ResolvedTask,
    ) -> Result<(), AgentsError> {
        let Some(queued) = self.queued.as_deref() else {
            return Ok(());
        };
        if in_file.task.block_id.is_some() {
            return Ok(());
        }
        if found.task.block_id.is_some() {
            return Err(on_its_way());
        }
        let digest = requests::intent_digest(
            &found.contents,
            &found.task,
            &self.folder,
            &found.scan,
        );
        let path = requests::slash_path(&found.relative);
        match queued.stuck_on(&path, None, &digest) {
            Some(stuck) => Err(pending(waiting(&stuck.reason, stuck.is_held))),
            None => Ok(()),
        }
    }

    /// The one-based line of the file for one of the notes with everything
    /// queued in them.
    pub(in crate::native) fn file_line(
        &self,
        path: &str,
        line: usize,
    ) -> usize {
        self.queued.as_deref().map_or(line, |queued| {
            queued.line_in_file(path, line.saturating_sub(1)) + 1
        })
    }

    /// Block IDs of a note that only the queue knows.
    pub(super) fn queued_ids(&self, path: &str) -> Vec<String> {
        let Some(queued) = self.queued.as_deref() else {
            return Vec::new();
        };
        queued
            .queue
            .pending()
            .into_iter()
            .filter(|(change, _)| change.target.path == path)
            .filter_map(|(change, _)| change.target.block.clone())
            .collect()
    }

    /// Refuse while something queued is still to change this task.
    pub(super) fn check_nothing_queued(
        &self,
        path: &str,
        id: &str,
    ) -> Result<(), AgentsError> {
        if self.queued_ids(path).iter().any(|queued| queued == id) {
            return Err(on_its_way());
        }
        Ok(())
    }

    fn way(
        &self,
        settings: &NoteTaskSettings,
        edit: &Edit<'_>,
        steps: &[Step],
    ) -> Result<Way, AgentsError> {
        let Some(queued) = self.queued.as_deref() else {
            return Ok(Way::File(
                edit.before.to_owned(),
                edit.after.to_owned(),
            ));
        };
        let now = Version::new(edit, edit.before, settings, &self.folder)?;
        let id = now.task.block_id.as_deref();
        if let Some(stuck) = queued.stuck_on(edit.path, id, &now.digest) {
            return Err(pending(waiting(&stuck.reason, stuck.is_held)));
        }
        let host = hostname_slug();
        for step in steps {
            let route = enqueue::route(
                &self.root,
                &queued.queue,
                &host,
                edit.path,
                &step.operation,
            )
            .map_err(|message| AgentsError::io("io_error", message))?;
            match route {
                Route::Queue => {}
                Route::Direct => return self.in_file(settings, edit, queued),
                Route::Wait(reason) => return Err(pending(reason)),
            }
        }
        if steps.is_empty() {
            self.in_file(settings, edit, queued)
        } else {
            Ok(Way::Queue)
        }
    }

    /// The edit in the file, where nothing that is queued may end up.
    fn in_file(
        &self,
        settings: &NoteTaskSettings,
        edit: &Edit<'_>,
        queued: &Projection,
    ) -> Result<Way, AgentsError> {
        if queued.text(edit.path).is_none() {
            return Ok(Way::File(
                edit.before.to_owned(),
                edit.after.to_owned(),
            ));
        }
        let file = self.root.join(edit.path);
        let text = fs::read_to_string(&file).map_err(|error| {
            AgentsError::io(
                "io_error",
                format!("read {}: {error}", file.display()),
            )
        })?;
        let line = queued.line_in_file(edit.path, edit.line);
        let before = edit.block(edit.before, settings)?;
        let after = edit.block(edit.after, settings)?;
        match task_at(&text, line, settings) {
            Some(task)
                if task.text == before
                    && !queued.changes(edit.path, edit.line) =>
            {
                let written = vault_block_merge::replace(&text, &task, &after);
                Ok(Way::File(text, written))
            }
            _ => Err(on_its_way()),
        }
    }

    fn enqueue(
        &self,
        path: &str,
        steps: Vec<Step>,
        mut files: Vec<FileChange>,
        now: NaiveDateTime,
    ) -> Result<(), AgentsError> {
        let io = |error: std::io::Error| {
            AgentsError::io(
                "io_error",
                format!("cannot use the note queue: {error}"),
            )
        };
        let host = hostname_slug();
        let ts = clock_at(now).instant;
        let mut queue = Queue::read(&self.root).map_err(io)?;
        let mut changes = Vec::new();
        for step in steps {
            let mut key = step.key.clone();
            let mut times = 1;
            // The note is not the way an earlier change like this one left
            // it, or there would be nothing to do. So this is another.
            let change = loop {
                let draft = Draft {
                    key: &key,
                    target: Target {
                        path: path.to_owned(),
                        block: step.block.clone(),
                    },
                    after: Vec::new(),
                    operation: step.operation.clone(),
                };
                match enqueue::enqueue(&queue, &host, &ts, draft) {
                    Enqueued::New(change) => break change,
                    Enqueued::Known(_) => {
                        times += 1;
                        key = format!("{} {times}", step.key);
                    }
                }
            };
            queue.streams.queued.push(change.clone());
            changes.push(change);
        }
        // The queue comes last. Whoever sees the change there finds the
        // agent note it names.
        files.push(
            enqueue::file_change(&self.root, &host, &changes).map_err(io)?,
        );
        vault_rewrite::write_locked(
            &self.root,
            &ob::child_env(),
            "bob agents",
            files,
        )
        .map_err(write_failed)
    }

    /// How the Work Log tells of this request, if it was claimed before. A
    /// claim that somebody dropped, or that waits for an answer, is not made
    /// again.
    pub(super) fn earlier_pickup(
        &self,
        request: &str,
    ) -> Result<Option<Pickup>, AgentsError> {
        let request = inert_single_line(request.trim());
        let Some(queued) = self.queued.as_deref() else {
            return Ok(None);
        };
        let mut pickup = None;
        for (change, state) in queued.queue.changes() {
            let Some(Operation::ClaimTask(claim)) = operation::known(change)
            else {
                continue;
            };
            if claim.request != request {
                continue;
            }
            if state == State::Dismissed {
                return Err(AgentsError::refused(
                    "request_conflict",
                    format!(
                        "the claim of request `{request}` was dismissed; to ask again, edit the task"
                    ),
                ));
            }
            let stuck = queued
                .stuck
                .iter()
                .find(|stuck| stuck.change.event == change.event);
            if let Some(stuck) = stuck {
                return Err(pending(waiting(&stuck.reason, stuck.is_held)));
            }
            pickup = Some(claim.pickup);
        }
        Ok(pickup)
    }

    /// Refuse to take a task from a claim that is still on its way, unless
    /// `supersedes` names its agent.
    pub(super) fn check_rival(
        &self,
        replaced: &[String],
        supersedes: Option<&str>,
    ) -> Result<(), AgentsError> {
        let Some(queued) = self.queued.as_deref() else {
            return Ok(());
        };
        let rival = queued.queue.pending().into_iter().find_map(|(it, _)| {
            let Some(Operation::ClaimTask(claim)) = operation::known(it) else {
                return None;
            };
            let stem = claim.agent_note.strip_suffix(".md")?;
            let stem = stem.rsplit('/').next()?.to_owned();
            (replaced.contains(&stem)
                && supersedes.map(str::trim) != Some(stem.as_str()))
            .then_some(claim)
        });
        match rival {
            Some(claim) => Err(AgentsError::refused(
                "request_conflict",
                format!(
                    "this task is already claimed by request `{}` ({}), and that change is still on its way",
                    claim.request, claim.agent_note
                ),
            )),
            None => Ok(()),
        }
    }
}

fn pending(message: String) -> AgentsError {
    AgentsError::io(NOTE_QUEUE_PENDING, message)
}

fn on_its_way() -> AgentsError {
    pending(
        "a queued change to this task is still on its way; try again after the next sync, or see bob vault-sync status"
            .to_owned(),
    )
}
