//! Row model for the read-only reference-library index.
//!
//! [`RefRow`] is the one-row-per-note serde model from the `index` phase of
//! `plan:202610/bob_ref_reference_library.md`. Field order below is the JSON
//! field order. Only `frontmatter_status` is conditional (`present only when
//! `status_sync` is not `ok`); every other `Option` serializes as `null`.
use serde::{Deserialize, Serialize};

use crate::native::note_queue::reading::QueuedReading;

/// One indexed reference note.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RefRow {
    pub path: String,
    pub link: String,
    pub title: String,
    /// Frontmatter `id`, exposed as the stable handle used by reference clients.
    pub marker_id: Option<String>,
    pub origin: String,
    pub ref_type: Option<String>,
    pub era: String,
    pub status: Option<String>,
    pub status_sync: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frontmatter_status: Option<String>,
    pub legacy_status: Option<String>,
    pub reading_state: String,
    pub reading_state_source: String,
    /// True when the note's single `^ref` tracker is Blocked `[?]`:
    /// an overlay on the reading lane, always present in JSON.
    pub blocked: bool,
    /// Typed reasons the selected reading task is blocked. Always
    /// present; `[]` when `blocked` is false or no reason remains on
    /// the line.
    pub blocked_by: Vec<BlockedReason>,
    pub parent: Option<String>,
    /// Project and area ancestry from the frontmatter `parent`, nearest
    /// first; `[]` when no home resolves. Always present in JSON.
    pub parent_chain: Vec<ParentChainEntry>,
    pub task: Option<RefTaskView>,
    /// The settled book project behind a `books` reference (`null`
    /// otherwise). List and find strip `chapters.rows`; show keeps it.
    pub book: Option<BookView>,
    pub urls: Vec<String>,
    /// The note-local `earlier:` lineage: live readings under `ref/` and
    /// replaced captures under `ref_history/`, in file order. Empty notes
    /// serialize as `[]`.
    pub earlier: Vec<super::lineage::EarlierEntry>,
    /// The reading number (1 + the `ref/` entries in `earlier:`). `Some`
    /// for rows in a family of two or more, and for rows that carry a
    /// `Reading` entry even when it dangles; else `null`.
    pub reading: Option<u32>,
    pub identity: RefIdentity,
    /// Safe synthesis-agent attribution from `agent` and `agent_url`.
    pub agent: Option<String>,
    pub agent_url: Option<String>,
    pub author: Option<String>,
    pub published: Option<String>,
    pub video_format: Option<String>,
    pub captured: Option<String>,
    pub added: Option<String>,
    pub added_source: Option<String>,
    pub added_at: Option<String>,
    pub finished: Option<String>,
    pub finished_source: Option<String>,
    pub source_pdf: Option<String>,
    pub audio: Option<String>,
    pub annotation_count: usize,
    pub comment_count: usize,
    pub snapshot: Option<RefSnapshot>,
    pub research_ref: Option<String>,
    pub source_markdown: Option<String>,
    pub superseded_by: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    /// Frontmatter `id`, also exposed as `marker_id` in JSON.
    #[serde(skip_serializing)]
    pub id: Option<String>,
    /// Frontmatter `source_block`, kept out of JSON; only the zorg-era
    /// coverage count reads it to subtract already-mirrored records.
    #[serde(skip_serializing)]
    pub source_block: Option<String>,
    /// Frontmatter `source_path`, kept out of JSON; only the zorg-era
    /// coverage count reads it to subtract already-mirrored records.
    #[serde(skip_serializing)]
    pub source_path: Option<String>,
    /// Frontmatter `source_id`, kept out of JSON; only the zorg-era
    /// coverage count reads it to tell records sharing one owner block
    /// apart.
    #[serde(skip_serializing)]
    pub source_id: Option<String>,
    /// Frontmatter `source_blocks`, kept out of JSON; only the zorg-era
    /// coverage count reads it so one book note can mirror several
    /// folded chapter blocks.
    #[serde(skip_serializing)]
    pub source_blocks: Vec<String>,
    /// The family key: the root member's path. Kept out of JSON; only
    /// family reasoning reads it.
    #[serde(skip_serializing)]
    pub family: String,
    /// The reading-state rank of the family's newest reading (the row's
    /// own rank for a family of one). Kept out of JSON; only
    /// primary-match order reads it, to place a whole family as one block.
    #[serde(skip_serializing)]
    pub family_rank: u8,
    /// Whether a later reading exists in this row's family. Kept out of
    /// JSON; only the `v1` chip reads it (`later:` on show rows carries
    /// the paths).
    #[serde(skip_serializing)]
    pub has_later: bool,
    /// True when any v2 candidate exists for this ref (or the body holds
    /// the managed embed); kept out of JSON, only `-g` reads it.
    #[serde(skip_serializing)]
    pub v2: bool,
    /// The selected reading-task line, used to fill `blocked_by`.
    #[serde(skip_serializing)]
    pub task_line: Option<String>,
}

/// One area or project note in a reference's `parent_chain`, the home
/// ancestry walked from its frontmatter `parent`, nearest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ParentChainEntry {
    /// Vault-relative note path without `.md` (the stem for root notes).
    pub route: String,
    pub kind: ParentChainKind,
    /// True only for a project whose frontmatter `status` is done or
    /// canceled; always false for areas.
    pub closed: bool,
}

/// The home kind of a [`ParentChainEntry`]; other notes are never emitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ParentChainKind {
    Project,
    Area,
}

/// A settled book project behind one `books` reference (phase `state`):
/// the additive `book` JSON on list/show/find. `rows` carries one entry
/// per chapter task with its `chapters.json` locator; it is populated on
/// detail reads (`show`) and stripped on keystroke and queue views
/// (`find`, `list`), which keep one row per book with the kicker fields.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct BookView {
    /// Vault-relative project path (`book_<id>.md`).
    pub project: String,
    pub chapters: BookChapters,
}

/// Chapter rollup for one book: totals plus the current chapter.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct BookChapters {
    pub total: usize,
    pub read: usize,
    pub skipped: usize,
    pub current: Option<BookCurrent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<BookChapterRow>,
}

/// The chapter `bob ref today` targets: In Progress or Next first, else
/// the first open unblocked chapter in chain order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct BookCurrent {
    pub block_id: String,
    pub title: String,
    pub link: String,
    pub status_symbol: char,
    pub status_name: String,
}

/// One chapter task with its stored locator.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct BookChapterRow {
    pub block_id: String,
    pub title: String,
    pub link: String,
    pub locator: Option<crate::native::books::Locator>,
    pub length: Option<crate::native::books::Length>,
    pub status_symbol: char,
    pub status_name: String,
}

/// One located reading task, serialized after `parent_chain` and always
/// present (`null` when there is no task). One `(path, block_id)` join
/// works for both eras.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RefTaskView {
    pub path: String,
    pub block_id: Option<String>,
    pub link: String,
    pub mark: char,
    pub archived: bool,
    /// One of `highest | high | medium | low | lowest`, else `null`.
    pub priority: Option<String>,
    /// Strict `[scheduled::]` calendar date, past or future, else `null`.
    pub scheduled: Option<String>,
    /// Set while a server has only queued the task. `path` and `link` are
    /// where it is meant to go, and nothing is there yet. Serialized as
    /// `true`, and left out otherwise.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "as_true"
    )]
    pub queued: Option<QueuedReading>,
}

fn as_true<S: serde::Serializer>(
    _: &Option<QueuedReading>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_bool(true)
}

/// Why a reading task is blocked, in `effective_block_reasons` order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind")]
pub(crate) enum BlockedReason {
    #[serde(rename = "local_dependency")]
    LocalDependency {
        prerequisites: Vec<BlockedPrerequisite>,
    },
    #[serde(rename = "local_schedule")]
    LocalSchedule { date: String },
    #[serde(rename = "project")]
    Project { project: String, link: String },
}

/// One open prerequisite named by `[dependsOn::]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct BlockedPrerequisite {
    pub id: String,
    pub title: String,
    pub path: String,
    pub block_id: Option<String>,
    pub link: String,
    pub mark: char,
    pub ref_path: Option<String>,
}

/// Stored identity keys for one row.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RefIdentity {
    pub keys: Vec<String>,
    pub arxiv: Option<String>,
    pub doi: Option<String>,
}

/// The last scan's snapshot, or `None` when the note was never synced.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RefSnapshot {
    pub synced_at: Option<String>,
    pub highlights_count: Option<serde_json::Value>,
}

impl RefRow {
    /// A copy without chapter detail rows: queue and keystroke views
    /// keep one row per book with the kicker fields only.
    pub(crate) fn without_book_rows(&self) -> RefRow {
        let mut slim = self.clone();
        if let Some(book) = slim.book.as_mut() {
            book.chapters.rows.clear();
        }
        slim
    }
}

/// A machine-stable diagnostic attached to a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Diagnostic {
    pub code: String,
    pub detail: String,
}

impl Diagnostic {
    pub(crate) fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            detail: detail.into(),
        }
    }
}

/// Per-build coverage disclosure.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Coverage {
    pub ref_dir: String,
    pub notes: usize,
    pub skipped: usize,
    pub intake: String,
    pub scope: String,
    pub annotations: String,
    /// Set only by `list -g` when the vault Git pass fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_dates: Option<String>,
}

impl Coverage {
    pub(crate) fn scope_text() -> String {
        "Only notes under ref/ are indexed. Zorg-era status:: reading records outside ref/ are not until `bob ref migrate-zorg` moves them into ref/zorg/; run `bob ref doctor` to count any that remain. Absence from this index is never proof that something was not read.".to_string()
    }

    pub(crate) fn annotations_text() -> String {
        "Annotations are the snapshot written by the last Highlights scan, not live PDF state.".to_string()
    }
}

/// Library counts over non-superseded rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct LibraryCounts {
    pub notes: usize,
    pub finished: usize,
    pub started: usize,
    pub queued: usize,
    pub dropped: usize,
    pub unknown: usize,
}

/// Strip one layer of `[[...]]` brackets, keeping any `|alias` target head.
pub(crate) fn strip_wikilink_brackets(value: &str) -> String {
    let trimmed = value.trim();
    if let Some(inner) = trimmed
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
    {
        inner.split('|').next().unwrap_or("").trim().to_string()
    } else {
        trimmed.to_string()
    }
}

/// Reduce a `parent` frontmatter value to its bare note name.
pub(crate) fn bare_parent_name(value: &str) -> Option<String> {
    let target = strip_wikilink_brackets(value);
    let target = target.split('#').next().unwrap_or("").trim();
    (!target.is_empty()).then(|| target.to_string())
}
