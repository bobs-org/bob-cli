//! Leaving the reading task of a new reference to another machine
//! (`docs/vault-git-sync.md`, Note queue).
//!
//! Server intake files the PDF and the reference note itself. The reading task
//! goes into an area or project note that Bryan edits on the Mac, so it is
//! queued: the reference and the line that queues its task are written in one
//! step, and go into one commit. A crash or a failure leaves both or neither,
//! so there is never a task without its reference or the other way round.
//!
//! Only intake does this. A full scan and `bob ref sync` are the Mac's work,
//! and a book writes its own project notes.

use super::reading_execute::{
    reading_lines, ReadingInsertInputs, ReadingTaskExecution,
    ReadingTaskExecutionAction,
};
use super::*;
use crate::native::{
    note_queue::{
        enqueue::{self, Draft, Enqueued, Route},
        operation::Operation,
        reading::InsertReading,
        Queue, Queued, Target,
    },
    pref_journal, ref_tasks as ref_tasks_mod,
    vault_rewrite::{self, FileChange},
    vault_sync,
};

fn read_queue(config: &Config) -> Result<Queue> {
    Queue::read(&config.bob_dir).map_err(|error| {
        CommandError::new(format!("cannot read the note queue: {error}"))
    })
}

fn vault_path(config: &Config, path: &Path) -> String {
    path.strip_prefix(&config.bob_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The change without anything in it, to ask how it would travel.
fn blank() -> Operation {
    Operation::InsertReading(InsertReading {
        block: String::new(),
        reference: String::new(),
        reading: None,
        preferred_id: None,
        is_reopened: false,
        creates_note: false,
    })
}

/// How the reading task this plan adds gets into its note. The caller holds
/// `bob_sync.lock`.
pub(super) fn route(config: &Config, plan: &PdfSyncPlan) -> Result<Route> {
    let Some(ReadingTaskAction::Insert {
        destination_route, ..
    }) = plan.reading_task_plan.as_ref().map(|plan| &plan.action)
    else {
        return Ok(Route::Direct);
    };
    enqueue::route(
        &config.bob_dir,
        &read_queue(config)?,
        &vault_sync::hostname_slug(),
        &format!("{destination_route}.md"),
        &blank(),
    )
    .map_err(CommandError::new)
}

/// Where this machine queues its changes.
pub(super) fn stream_path(config: &Config) -> PathBuf {
    config.bob_dir.join(format!(
        "{}/{}.jsonl",
        pref_journal::NOTE_QUEUE.dir,
        vault_sync::hostname_slug()
    ))
}

/// Reserve an ID for the reading task and make the change that will add it.
/// Nothing is written: the reference embeds the ID, and
/// [`write_with_note`] files both.
pub(super) fn queue_reading_insert(
    config: &Config,
    inputs: ReadingInsertInputs<'_>,
    is_reopened: bool,
) -> Result<(ReadingTaskExecution, Queued)> {
    let destination = config
        .bob_dir
        .join(format!("{}.md", inputs.destination_route));
    let (line, children) = reading_lines(&inputs);
    let current = ref_tasks_mod::read_destination(&destination)
        .map_err(CommandError::new)?;
    let pairs = crate::native::collect_done::ArchivePairIndex::read_vault(
        &config.bob_dir,
    )
    .map_err(|error| {
        CommandError::new(format!("refusing to reserve archive IDs: {error}"))
    })?;
    let promised = ref_tasks_mod::promised_ids(&config.bob_dir, &destination)
        .map_err(CommandError::new)?;
    let block_id = ref_tasks_mod::free_block_id(
        &config.bob_dir,
        &destination,
        current.as_deref().unwrap_or_default(),
        &pairs,
        &promised,
        &line,
        inputs.prefer_block_id,
        inputs.reading.as_ref(),
    )
    .map_err(CommandError::new)?;
    let block = ref_tasks_mod::reading_block(&line, &block_id, &children);
    let task_line = block.lines().next().unwrap_or_default().to_string();

    let queue = read_queue(config)?;
    let host = vault_sync::hostname_slug();
    let ts = pref_journal::event_timestamp()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let reference = format!("{}.md", inputs.ref_target);
    let mut times = 1;
    let change = loop {
        // The reference and its change are filed together. So one like it is
        // from a reference that has gone, or was finished, since.
        let key = format!("{reference} {block} {times}");
        let draft = Draft {
            key: &key,
            target: Target {
                path: vault_path(config, &destination),
                block: Some(block_id.clone()),
            },
            after: Vec::new(),
            operation: Operation::InsertReading(InsertReading {
                block: block.clone(),
                reference: reference.clone(),
                reading: inputs.reading.clone(),
                preferred_id: inputs.prefer_block_id.map(str::to_string),
                is_reopened,
                creates_note: current.is_none(),
            }),
        };
        match enqueue::enqueue(&queue, &host, &ts, draft) {
            Enqueued::New(change) => break change,
            Enqueued::Known(_) => times += 1,
        }
    };
    let execution = ReadingTaskExecution {
        destination,
        block_id,
        task_line,
        action: ReadingTaskExecutionAction::Queued,
    };
    Ok((execution, change))
}

/// Write the reference note and queue its reading task in one step.
pub(super) fn write_with_note(
    config: &Config,
    plan: &PdfSyncPlan,
    rendered_note: &str,
    change: Queued,
) -> Result<()> {
    let failed = |error: std::io::Error| {
        CommandError::new(format!("cannot use the note queue: {error}"))
    };
    let mut files = Vec::new();
    let before = plan.note.contents();
    if before.as_deref() != Some(rendered_note) {
        files.push(FileChange {
            path: vault_path(config, &plan.note_path),
            before: before.map(|text| text.as_bytes().to_vec()),
            after: Some(rendered_note.as_bytes().to_vec()),
            force_add: false,
        });
    }
    files.push(
        enqueue::file_change(
            &config.bob_dir,
            &vault_sync::hostname_slug(),
            &[change],
        )
        .map_err(failed)?,
    );
    vault_rewrite::write_locked(
        &config.bob_dir,
        &crate::native::ob::child_env(),
        COMMAND_NAME,
        files,
    )
    .map_err(|failure| {
        CommandError::new(match failure.hint {
            Some(hint) => format!("{}; {hint}", failure.message),
            None => failure.message,
        })
    })
}
