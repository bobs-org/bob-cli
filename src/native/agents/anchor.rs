//! `bob agents anchor`: give one requested task a block ID, twin-safely.
//!
//! The dispatch bridge anchors a request before it records anything
//! durable, so every later write names the task as `path#^id`. One anchor
//! is one guarded write planned under the vault lock against bytes read
//! under it:
//!
//! 1. Resolve the task the `requests` record described
//!    ([`requests::resolve_guarded_task`]): the locator, the note revision,
//!    the intent digest, and the twin occurrence. When the note changed, an
//!    id-less locator is re-resolved by intent digest plus occurrence, so
//!    identical twin lines are never confused. A mismatch exits 3 and a
//!    closed task exits 2; neither writes anything.
//! 2. When the task has no block ID, mint one with the machinery `bind`
//!    uses and append it to the task line. Nothing else on the line, and no
//!    other line, changes.
//!
//! A task that already has a block ID is reported with `changed: false`, so
//! a replay leaves the file byte-identical. The intent digest is the same
//! before and after, because it never covers the line's own block ID.

use std::path::PathBuf;

use crate::native::note_tasks::{self, NoteTaskSettings};

use super::{
    bind::{logical_lines, mint_id, replace_line, request_error, slash_path},
    requests::{
        self, block_digest, intent_digest, note_revision, TaskGuard,
        DIGEST_LEN, REVISION_LEN,
    },
    store::{AgentsError, AgentsVault},
};

/// Raw `bob agents anchor` input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AnchorInput {
    pub(crate) locator: String,
    /// The record's `intent_digest`.
    pub(crate) expect: String,
    /// The record's `note_revision`.
    pub(crate) revision: String,
    /// The record's `occurrence`.
    pub(crate) occurrence: usize,
}

/// What an anchor reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AnchorReport {
    /// The task line was written.
    pub(crate) changed: bool,
    /// `path#^block-id` after the anchor.
    pub(crate) locator: String,
    pub(crate) block_id: String,
    pub(crate) block_id_minted: bool,
    /// Vault-relative residence note.
    pub(crate) residence: String,
    /// One-based task line.
    pub(crate) line: usize,
    /// The block digest after the anchor.
    pub(crate) digest: String,
    /// The intent digest, unchanged by the anchor.
    pub(crate) intent_digest: String,
    /// The residence note's revision after the anchor.
    pub(crate) note_revision: String,
}

/// A planned anchor: the residence note's path, bytes as read, bytes to
/// write, and the report.
#[derive(Debug, Clone)]
pub(crate) struct AnchorPlan {
    pub(crate) residence: (PathBuf, String, String),
    pub(crate) report: AnchorReport,
}

/// Plan one anchor against the vault as it is now. Reads only.
pub(crate) fn plan_anchor(
    vault: &AgentsVault,
    settings: &NoteTaskSettings,
    input: &AnchorInput,
) -> Result<AnchorPlan, AgentsError> {
    let guard = TaskGuard {
        intent_digest: parse_hex("--expect", &input.expect, DIGEST_LEN)?,
        revision: parse_hex("--revision", &input.revision, REVISION_LEN)?,
        occurrence: input.occurrence,
    };
    let resolved = requests::resolve_guarded_task(
        &vault.root,
        settings,
        &vault.folder,
        &input.locator,
        &guard,
    )
    .map_err(request_error)?;
    let index = resolved.task.line_index;
    let (block_id, after) = match &resolved.task.block_id {
        Some(id) => (id.clone(), resolved.contents.clone()),
        None => {
            let id = mint_id(&resolved, settings, vault)?;
            let line = logical_lines(&resolved.contents)
                .get(index)
                .copied()
                .unwrap_or_default();
            let anchored = format!("{} ^{id}", line.trim_end());
            let after = replace_line(&resolved.contents, index, &anchored);
            (id, after)
        }
    };
    if after != resolved.contents
        && let Err(message) =
            crate::native::agent_tags::check_sase_block_preservation_with_anchor(
                &resolved.contents,
                &after,
                Some(index),
                settings,
            )
    {
        return Err(AgentsError::refused(
            crate::native::agent_tags::AGENT_REQUEST_REFUSED,
            message,
        ));
    }
    let rescanned = note_tasks::scan(&after, settings);
    let task = rescanned.task_at(index).unwrap_or(&resolved.task);
    let residence = slash_path(&resolved.relative);
    let report = AnchorReport {
        changed: after != resolved.contents,
        locator: format!("{residence}#^{block_id}"),
        block_id_minted: resolved.task.block_id.is_none(),
        block_id,
        line: index + 1,
        digest: block_digest(&after, task, &rescanned),
        intent_digest: intent_digest(&after, task, &vault.folder, &rescanned),
        note_revision: note_revision(&after),
        residence,
    };
    Ok(AnchorPlan {
        residence: (
            vault.root.join(&resolved.relative),
            resolved.contents,
            after,
        ),
        report,
    })
}

/// A lower-case hex value of exactly `len` digits.
fn parse_hex(flag: &str, raw: &str, len: usize) -> Result<String, AgentsError> {
    let value = raw.trim().to_ascii_lowercase();
    if value.len() == len && value.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        Ok(value)
    } else {
        Err(AgentsError::refused(
            "invalid_value",
            format!(
                "{flag} {raw:?} is not a {len}-hex value from `bob agents \
                 requests`"
            ),
        ))
    }
}
