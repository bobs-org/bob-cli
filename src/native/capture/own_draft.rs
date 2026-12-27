//! Capturing a draft that another command wrote.
//!
//! The draft goes through everything that `bob capture` does without options:
//! the planner, every refusal, today's links and the guarded write. Nothing
//! is printed here. The caller says what happened in its own words.

use super::*;
use crate::native::task_todos::confirm;

/// What a draft wrote, or would write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CapturedDraft {
    /// The note of each item in the vault, in draft order.
    pub(crate) notes: Vec<PathBuf>,
    /// What today's note says about the tasks that start an agent.
    pub(crate) day_links: Vec<String>,
    pub(crate) warnings: Vec<String>,
}

/// Capture `draft`, or only plan it in a dry run. A failure of either leaves
/// every note as it was, and a dry run fails wherever the write would.
pub(crate) fn capture_draft(
    bob_dir: &Path,
    draft: &str,
    is_dry_run: bool,
) -> Result<CapturedDraft, CaptureError> {
    let result = capture(CaptureRequest {
        bob_dir: absolute_bob_dir(bob_dir.to_path_buf()),
        dry_run: is_dry_run,
        raw_text: draft.to_owned(),
        ..CaptureRequest::default()
    })?;
    // `bob capture` previews this question. Nobody can answer it here.
    if let Some(report) = &result.agent_todo
        && let Some(refusal) = confirm::refusal(report, None, "this draft")
    {
        return Err(CaptureError::io_code(refusal.message, refusal.code));
    }
    let items = if result.captures.is_empty() {
        std::slice::from_ref(&result.item)
    } else {
        &result.captures
    };
    Ok(CapturedDraft {
        notes: items
            .iter()
            .map(|item| PathBuf::from(&item.relative_target))
            .collect(),
        day_links: result
            .agent_handoff
            .day_links
            .iter()
            .filter_map(|link| link.text.clone())
            .collect(),
        warnings: result
            .warnings
            .iter()
            .map(|warning| warning.message().into_owned())
            .collect(),
    })
}
