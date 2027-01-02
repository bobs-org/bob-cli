//! The read-only request contract behind `bob agents requests`.
//!
//! A request is a live `#task` whose own line carries one of the reserved
//! family tags ([`agent_tags::AGENT_REQUEST_TAGS`]). Retired spellings stay
//! listed so the bridge can refuse them. Each request becomes one versioned
//! record: a stable locator, a digest of the whole task block, the lane, the
//! request mode (a retired tag wins over `#agent` even when it comes second),
//! the residence note and its `parent` chain, a quoted snapshot (ordered rows,
//! attachments, relations, metadata), dispatch flags, and the agent links
//! already on the line. A caller can ask for the open tasks that own a `sase`
//! block without a tag as well; the block stays opaque text.
//!
//! Bob knows nothing about SASE here. Routing a request to a project,
//! deciding privacy, and refusing ineligible work belong to the bridge; this
//! module only reports vault facts. It never writes the vault. Selection is
//! by lane (`[ ]`, `[*]`, `[/]` eligible; derived `[?]` Blocked listed but
//! ineligible; Done and Cancelled never listed), never by a Dataview-style
//! "not completed" test, which would let a cancelled `[-]` task through.

mod attachments;
mod draft;
mod export;
mod instructions;
mod logged;
mod mail;
mod notes;
mod parts;
mod reports;
mod rows;
mod targets;
mod waits;

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::LazyLock,
};

pub(crate) use draft::{
    AgentWaitJson, DraftVault, End, LinkWait, Tagged, TaskAt,
};
pub(crate) use export::ExportKind;
use instructions::ChainInstructions;
pub(crate) use logged::LoggedRunRecord;
pub(crate) use mail::MailEntry;
pub(crate) use notes::{waiting, Notes, NOTE_QUEUE_PENDING};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::native::{
    agent_instructions::{self, AgentInstructions},
    agent_tags,
    capture::list_item_body,
    done_archive::is_archive_path,
    env as bob_env, idea_notes,
    note_stamp::{classify_note_text, strip_note_stamp, NoteLead},
    note_tasks::{
        self, sase_blocks::SaseBlock, NoteTask, NoteTaskScan, NoteTaskSettings,
    },
    projects::{
        frontmatter_is_album, frontmatter_is_area, frontmatter_is_notebook,
        frontmatter_is_project, frontmatter_is_record, frontmatter_value,
        parse_frontmatter, project_name_aliases, sase_project,
        wikilink_path_target,
    },
    questions::lookup::{QuestionLookup, RequestQuestion},
    relation_labels::Prefs,
    sase_opener,
    task_anatomy::{self, AnatomyRole, AnatomyRow},
    task_answer::answer_lines,
    task_reqs::{self, ReqNode},
    task_status_hooks::{self, TaskStatusType},
    task_todos::{self, TaskTodos, TodoItem},
    task_warning_row::{filed_refusals, warning_kind, WarningKind},
    vault_cache::{self, CacheError},
    vault_links::{LinkResolution, NoteIndex, VaultLinkResolver},
};

use super::{
    ownership::{MachineOwnership, MachineRouting},
    waits::{unfinished, Wait, WaitRule, Waits},
};

/// Length of the hex block digest. The dispatch loop keys requests as
/// `bob:req:<digest>`, so the digest is wider than a line ref's 8 hex.
pub(crate) const DIGEST_LEN: usize = 12;

/// Length of the hex [`note_revision`].
pub(crate) const REVISION_LEN: usize = 16;

/// The marker that opens a managed agent refusal row, the one child bullet
/// `- ⚠️ AGENT: <reason> · <fix>` the dispatch bridge writes under a task
/// it refused. Such rows never count as intent ([`intent_digest`]).
pub(crate) const AGENT_REFUSAL_MARKER: &str = WarningKind::Agent.marker();

/// Longest `parent` chain walked before the walk stops (cycle guard).
const MAX_CHAIN_DEPTH: usize = 16;

/// Title reported when stripping tags and links leaves nothing.
const UNTITLED: &str = "(untitled)";

/// Maximum bytes returned by one opt-in task attachment read.
pub(crate) const MAX_REQUEST_ATTACHMENT_BYTES: u64 = 16 * 1024 * 1024;

const FACTS_NAMESPACE: &str = "agent_requests";
const FACTS_SCHEMA: u32 = 5;
const FACTS_INPUT: &[u8] = b"agent-requests-v5";

const IMAGE_EXTENSIONS: &[&str] = &[
    "apng", "avif", "bmp", "gif", "heic", "jpeg", "jpg", "png", "svg", "tif",
    "tiff", "webp",
];

static PAREN_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\([A-Za-z][A-Za-z0-9_-]*::\s*[^)]*\)")
        .expect("valid paren field regex")
});
static REPEAT_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\[(]repeat::\s*[^\])]*\S[^\])]*[\])]")
        .expect("valid repeat field regex")
});
static LADDER_PRIORITY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\[(]priority::\s*(?:high|medium|low|lowest)\s*[\])]")
        .expect("valid priority field regex")
});
static MARKDOWN_IMAGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"!\[[^\]]*\]\(\s*<?([^)>\s]+)>?(?:\s+[^)]*)?\)")
        .expect("valid markdown image regex")
});

// ------------------------------------------------------------------ model

/// One request record (`schema_version: 3`, or 4 with [`Self::waits_for`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Request {
    /// The stable task key: `path#^block-id`, or `path@hex8[~N]` for a task
    /// without a block ID.
    pub(crate) locator: String,
    pub(crate) block_id: Option<String>,
    /// Vault-relative path of the note the task line lives in.
    pub(crate) residence: String,
    /// One-based line of the task in its residence note.
    pub(crate) line: usize,
    /// Digest of the task line plus its child subtree ([`block_digest`]).
    pub(crate) digest: String,
    /// Zero-based index of this task among the note's identical task lines
    /// ([`intent_line`]), in document order.
    pub(crate) occurrence: usize,
    /// [`note_revision`] of the residence note's bytes.
    pub(crate) note_revision: String,
    /// [`block_digest`] without managed rows, the line's own block ID, and
    /// agent links ([`intent_digest`]).
    pub(crate) intent_digest: String,
    pub(crate) lane: &'static str,
    pub(crate) status_symbol: String,
    /// Why a Blocked task is held; null on every other lane.
    pub(crate) blocked_reason: Option<&'static str>,
    /// The lane allows dispatch: Ready, Next, or In Progress. An archived
    /// task never does.
    pub(crate) eligible: bool,
    /// The task is in the `done/` archive, where Bob only reads it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) archived: bool,
    /// The request mode: a retired family tag wins over `#agent` even when
    /// it comes second; otherwise the live `#agent` tag, or null.
    pub(crate) mode: Option<&'static str>,
    pub(crate) parent_chain: Vec<ChainEntry>,
    /// The configured machine that owns this request.
    pub(crate) machine: MachineOwnership,
    pub(crate) sase_block: SaseBlockRecord,
    /// How many TODOs the task still has (`docs/task-todos.md`). Never part
    /// of a digest, and 0 for a closed task.
    pub(crate) todo_count: usize,
    pub(crate) todos: Vec<RequestTodo>,
    pub(crate) snapshot: Snapshot,
    pub(crate) flags: Flags,
    pub(crate) agent_links: Vec<AgentLink>,
    /// The earlier runs filed in the task's Agent Log, newest first.
    pub(crate) logged_runs: Vec<LoggedRunRecord>,
    /// How far a question task's answer has come; null for any other task.
    /// Never the answer's text.
    pub(crate) question: Option<RequestQuestion>,
    /// The tasks whose work has to land before this one's agent may start.
    /// `None`, and no key, while no label holds an agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) waits_for: Option<Vec<Wait>>,
    /// Something in this record is only queued for the note so far. Every
    /// line number is then where the line is, or will be, in the file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) queued: bool,
    /// Nothing in the task or in what it waits for keeps its agent from
    /// starting. Counts only for a tagged task.
    #[serde(skip)]
    pub(crate) starts_now: bool,
}

/// One TODO still in the task, in document order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RequestTodo {
    /// One-based line in the residence note.
    pub(crate) line: usize,
    /// `title`, `req`, `note`, `checklist`, or `sase-block`.
    pub(crate) kind: &'static str,
    /// The marker as written, such as `TODO:` or `TODO(bryan):`.
    pub(crate) header: String,
    /// What follows it, as plain text of at most 120 characters.
    pub(crate) text: String,
}

impl From<&TodoItem> for RequestTodo {
    fn from(item: &TodoItem) -> Self {
        Self {
            line: item.line_index + 1,
            kind: item.kind.name(),
            header: item.header.clone(),
            text: item.excerpt.clone(),
        }
    }
}

/// The task-owned SASE recipe, reported as inert structured state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SaseBlockRecord {
    pub(crate) state: &'static str,
    pub(crate) text: Option<String>,
    pub(crate) line: Option<usize>,
    pub(crate) revision: Option<String>,
    pub(crate) diagnostics: Vec<SaseBlockDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SaseBlockDiagnostic {
    pub(crate) code: &'static str,
    pub(crate) line: usize,
    pub(crate) message: &'static str,
}

impl From<&SaseBlock> for SaseBlockRecord {
    fn from(block: &SaseBlock) -> Self {
        match block {
            SaseBlock::Absent => Self {
                state: "absent",
                text: None,
                line: None,
                revision: None,
                diagnostics: Vec::new(),
            },
            SaseBlock::Present {
                line,
                text,
                revision,
                machine: _,
            } => Self {
                state: "present",
                text: Some(text.clone()),
                line: Some(*line),
                revision: Some(revision.clone()),
                diagnostics: Vec::new(),
            },
            SaseBlock::Invalid { line, diagnostics } => Self {
                state: "invalid",
                text: None,
                line: Some(*line),
                revision: None,
                diagnostics: diagnostics
                    .iter()
                    .map(|diagnostic| SaseBlockDiagnostic {
                        code: diagnostic.code,
                        line: diagnostic.line,
                        message: diagnostic.message,
                    })
                    .collect(),
            },
        }
    }
}

/// One note on the walk from the residence note up its `parent` links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ChainEntry {
    pub(crate) stem: String,
    pub(crate) path: String,
    pub(crate) kind: &'static str,
    pub(crate) project_name_aliases: Vec<String>,
    pub(crate) sase_project: Option<String>,
    /// What the note tells every agent at or below it. Only an area or
    /// project note that says something, or tried to, has the key, and only
    /// on a request's own chain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) agent_instructions: Option<ChainInstructions>,
}

/// What the walk needs from one note.
#[derive(Debug, Clone)]
struct ChainNote {
    entry: ChainEntry,
    /// The `parent` link's target.
    parent: Option<String>,
    /// As the note has it, whatever kind of note it is.
    instructions: Option<AgentInstructions>,
}

/// The quoted task data a launch prompt may show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Snapshot {
    pub(crate) title: String,
    pub(crate) reqs: Vec<SnapshotReq>,
    pub(crate) notes: Vec<SnapshotNote>,
    pub(crate) images: Vec<String>,
    title_parts: Vec<parts::Part>,
    rows: Vec<rows::Row>,
    attachments: Vec<attachments::Attachment>,
    metadata: parts::Metadata,
    relations: Vec<targets::Relation>,
}

/// One numbered requirement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnapshotReq {
    /// One-based position among the task's requirements, document order.
    pub(crate) n: usize,
    /// Sibling-ordinal path (`2.1`).
    pub(crate) path: String,
    pub(crate) depth: usize,
    pub(crate) state: &'static str,
    /// The semantic req text: never a birth-minute field, anchor, or
    /// converted note lead.
    pub(crate) text: String,
    /// The req's valid birth minute (`YYYY-MM-DDTHH:MM`), omitted when it
    /// has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) created_at: Option<String>,
}

/// One note bullet owned by the task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnapshotNote {
    /// The `YYYY-MM-DD HH:MM` lead, when the note carries a canonical stamp.
    pub(crate) stamp: Option<String>,
    /// The agent that signed the stamp, if any.
    pub(crate) signer: Option<String>,
    pub(crate) depth: usize,
    pub(crate) text: String,
}

/// Facts that make a request a poor fit for unattended dispatch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Flags {
    /// The task is a Gmail Task: its line or a direct link-only bullet links
    /// a saved mail note, or could ([`Vault::mail_link`]).
    pub(crate) gmail: bool,
    /// The line carries a `repeat` recurrence field.
    pub(crate) recurring: bool,
    /// The line is a project's `^prj` task.
    pub(crate) prj_line: bool,
}

/// One `[[<agents.folder>/…]]` link on the task line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AgentLink {
    pub(crate) target: String,
    pub(crate) stem: String,
    pub(crate) alias: Option<String>,
}

/// Every request in the vault plus scan warnings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RequestScan {
    pub(crate) requests: Vec<Request>,
    pub(crate) warnings: Vec<String>,
}

/// A refused `--task` locator or an unreadable vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) exit_code: i32,
}

impl RequestError {
    fn refused(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit_code: 2,
        }
    }

    fn io(message: impl Into<String>) -> Self {
        Self {
            code: "io_error",
            message: message.into(),
            exit_code: 1,
        }
    }
}

/// One source position of a task-owned attachment or legacy image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ExportPosition {
    /// The title or the kind of row containing the embed.
    pub(crate) owner_kind: &'static str,
    /// One-based position within the corresponding owner kind (title is 1).
    pub(crate) owner_position: usize,
    /// One-based embed position on that owned line.
    pub(crate) embed_position: usize,
    /// One-based source line in [`RequestExport::note`].
    pub(crate) line: usize,
}

/// Bounded bytes for one task-owned file. Legacy image reads omit kind and ext.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RequestExport {
    pub(crate) index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ext: Option<String>,
    /// The Bob note containing the task and all source positions.
    pub(crate) note: String,
    pub(crate) positions: Vec<ExportPosition>,
    pub(crate) size: u64,
    pub(crate) sha256: String,
    pub(crate) base64: String,
}

// ------------------------------------------------------------------- lanes

/// A task's lane, read from its checkbox symbol first so a vault without a
/// Tasks status registry still reads Bob's lanes correctly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    Ready,
    Next,
    InProgress,
    Blocked,
    Done,
    Cancelled,
    Other { closed: bool },
}

impl Lane {
    pub(crate) fn of(symbol: char, status_type: TaskStatusType) -> Self {
        match symbol {
            ' ' => Self::Ready,
            '*' => Self::Next,
            '/' => Self::InProgress,
            '?' => Self::Blocked,
            'x' | 'X' => Self::Done,
            '-' => Self::Cancelled,
            _ => match status_type {
                TaskStatusType::Done => Self::Done,
                TaskStatusType::Cancelled => Self::Cancelled,
                other => Self::Other {
                    closed: !other.is_open(),
                },
            },
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Next => "next",
            Self::InProgress => "in_progress",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
            Self::Other { .. } => "other",
        }
    }

    /// Done, Cancelled, or another terminal status.
    pub(crate) fn is_closed(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Cancelled | Self::Other { closed: true }
        )
    }

    pub(crate) fn is_eligible(self) -> bool {
        matches!(self, Self::Ready | Self::Next | Self::InProgress)
    }
}

/// Lane of a scanned task.
pub(crate) fn task_lane(task: &NoteTask) -> Lane {
    Lane::of(task.status_symbol, task.status_type)
}

// -------------------------------------------------------------- digest

/// Digest of the task line plus its whole child subtree: SHA-256 over the
/// block's lines with trailing whitespace and line endings dropped, joined
/// by `\n`, as the first [`DIGEST_LEN`] hex digits. Task-owned SASE source is
/// additionally framed byte-for-byte, so recipe whitespace and delimiters
/// remain guarded.
pub(crate) fn block_digest(
    contents: &str,
    task: &NoteTask,
    scan: &NoteTaskScan,
) -> String {
    let mut hasher = Sha256::new();
    for (index, line) in block_lines(contents, task).into_iter().enumerate() {
        if index > 0 {
            hasher.update(b"\n");
        }
        hasher.update(line.trim_end().as_bytes());
    }
    update_sase_digest(&mut hasher, contents, task, scan);
    hex::encode(hasher.finalize())[..DIGEST_LEN].to_string()
}

/// The digest of what the task asks for: [`block_digest`] computed after
/// dropping managed refusal rows ([`AGENT_REFUSAL_MARKER`]) from the
/// subtree, the copies of one filed into a Notes drawer
/// ([`filed_refusals`]) included, and reading the task line as its [`intent_line`] (its own
/// trailing block ID and its agent links removed). Answers and everything
/// beneath them are dropped too. Anchoring a block ID, binding a link, or
/// writing, replacing, or clearing a refusal row or an answer never changes
/// it; any other edit inside the block does. A block with none of those has
/// `intent_digest == digest`.
pub(crate) fn intent_digest(
    contents: &str,
    task: &NoteTask,
    agents_folder: &str,
    scan: &NoteTaskScan,
) -> String {
    let task_lines: HashSet<usize> =
        scan.tasks().iter().map(|task| task.line_index).collect();
    let answers = answer_lines(&contents.lines().collect::<Vec<_>>(), scan);
    let filed = filed_refusals(contents, scan);
    let mut lines: Vec<String> = Vec::new();
    for (index, line) in block_lines(contents, task).into_iter().enumerate() {
        if index == 0 {
            lines.push(intent_line(
                line,
                task.block_id.as_deref(),
                agents_folder,
            ));
        } else if !answers.contains(&(task.line_index + index))
            && !filed.contains_key(&(task.line_index + index))
            && !is_managed_refusal_row(
                line,
                task.line_index + index,
                scan,
                &task_lines,
            )
        {
            lines.push(line.trim_end().to_owned());
        }
    }
    while lines.len() > 1 && lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let mut hasher = Sha256::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            hasher.update(b"\n");
        }
        hasher.update(line.as_bytes());
    }
    update_sase_digest(&mut hasher, contents, task, scan);
    hex::encode(hasher.finalize())[..DIGEST_LEN].to_string()
}

/// A real refusal row is a live list child of any recognized task. A row
/// under a nested task is still managed for that task, while fence examples
/// and ordinary prose remain part of their owner's intent.
fn is_managed_refusal_row(
    line: &str,
    line_index: usize,
    scan: &NoteTaskScan,
    task_lines: &HashSet<usize>,
) -> bool {
    is_refusal_row(line)
        && scan.markdown.lines.get(line_index).is_some_and(|info| {
            info.live
                && info
                    .parent
                    .is_some_and(|parent| task_lines.contains(&parent))
        })
}

/// Append length-framed raw direct-child SASE fences and the exact payload
/// revision. Raw source also protects empty and invalid candidates, including
/// opener/closer bytes and line endings.
fn update_sase_digest(
    hasher: &mut Sha256,
    contents: &str,
    task: &NoteTask,
    scan: &NoteTaskScan,
) {
    let fences: Vec<_> = scan.sase_fences(task.line_index).collect();
    if fences.is_empty() {
        return;
    }
    hasher.update(b"\0bob:sase-blocks:v2\0");
    hasher.update((fences.len() as u64).to_be_bytes());
    for fence in fences {
        let raw = &contents.as_bytes()[fence.bytes.clone()];
        hasher.update((raw.len() as u64).to_be_bytes());
        hasher.update(raw);
    }
    if let SaseBlock::Present { revision, .. } =
        scan.sase_block(task.line_index)
    {
        hasher.update(b"\0revision\0");
        hasher.update((revision.len() as u64).to_be_bytes());
        hasher.update(revision.as_bytes());
    }
}

/// A task line as intent: trailing whitespace, its own trailing `^id`
/// block-ID token, and every agent link under `agents_folder` (with the
/// space before it) removed. Two task lines are twins when these agree.
pub(crate) fn intent_line(
    line: &str,
    block_id: Option<&str>,
    agents_folder: &str,
) -> String {
    let mut text = line.trim_end();
    if let Some(id) = block_id
        && let Some(stripped) = text.strip_suffix(&format!("^{id}"))
        && (stripped.is_empty() || stripped.ends_with([' ', '\t']))
    {
        text = stripped.trim_end();
    }
    super::links::strip_agent_links_in(text, agents_folder)
        .trim_end()
        .to_owned()
}

/// A managed refusal row: a list item whose body opens with
/// [`AGENT_REFUSAL_MARKER`].
pub(crate) fn is_refusal_row(line: &str) -> bool {
    warning_kind(line) == Some(WarningKind::Agent)
}

/// The first [`REVISION_LEN`] hex of SHA-256 over a note's bytes.
pub(crate) fn note_revision(contents: &str) -> String {
    hex::encode(Sha256::digest(contents.as_bytes()))[..REVISION_LEN].to_string()
}

/// Zero-based index of `task` among the scanned tasks whose
/// [`intent_line`] equals its own, in document order. Anchoring one twin
/// never renumbers the other, because the block ID is not part of the
/// intent line.
pub(crate) fn twin_occurrence(
    lines: &[&str],
    scan: &NoteTaskScan,
    task: &NoteTask,
    agents_folder: &str,
) -> usize {
    let line_of = |task: &NoteTask| {
        intent_line(
            lines.get(task.line_index).copied().unwrap_or(""),
            task.block_id.as_deref(),
            agents_folder,
        )
    };
    let wanted = line_of(task);
    scan.tasks()
        .iter()
        .take_while(|other| other.line_index < task.line_index)
        .filter(|other| line_of(other) == wanted)
        .count()
}

/// The task line and every line of its block, in order, trailing blank
/// lines dropped.
pub(crate) fn block_lines<'a>(
    contents: &'a str,
    task: &NoteTask,
) -> Vec<&'a str> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, segment) in contents.split_inclusive('\n').enumerate() {
        if index > task.line_index && start >= task.block_end {
            break;
        }
        if index >= task.line_index {
            let text = segment.strip_suffix('\n').unwrap_or(segment);
            lines.push(text.strip_suffix('\r').unwrap_or(text));
        }
        start += segment.len();
    }
    while lines.len() > 1
        && lines.last().is_some_and(|line| line.trim().is_empty())
    {
        lines.pop();
    }
    lines
}

// ------------------------------------------------------------- the scan

/// Cached per-note facts: whether the note holds a live tagged task, whether
/// it holds an [untagged one with a `sase` block](owns_untagged_block), and
/// every Tasks `[id::]` on it with whether that task is open (for
/// Blocked-reason prerequisite lookups).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct NoteFacts {
    tagged: bool,
    untagged_block: bool,
    ids: Vec<(String, bool)>,
}

/// Vault-wide inputs shared by every record.
struct Vault<'a> {
    root: &'a Path,
    notes: Notes<'a>,
    /// The same projected text for every use of a linked note in this scan.
    texts: HashMap<PathBuf, Result<Rc<str>, String>>,
    reports: reports::Reports,
    settings: &'a NoteTaskSettings,
    agents_folder: &'a str,
    machine_routing: MachineRouting,
    /// The live notes.
    note_index: NoteIndex,
    /// The notes in `done/`, listed by the first name that no live note has.
    archive_index: Option<Result<NoteIndex, RequestError>>,
    /// The relation label journal, read by the first label.
    label_prefs: Option<Prefs>,
    /// Resolves mail links the way the Gmail watch does: over every note,
    /// not only the live ones.
    mail_resolver: VaultLinkResolver,
    /// Vault-relative path → whether the note counts as a saved email.
    mail_notes: HashMap<PathBuf, bool>,
    today: chrono::NaiveDate,
    /// Tasks id → whether any task with that id is open. Built lazily.
    ids: Option<HashMap<String, bool>>,
    /// Vault-relative path → what the chain walk reads there.
    chain_cache: HashMap<PathBuf, Option<ChainNote>>,
    /// Vault-relative path → the note's instructions with resolved links.
    instructions: HashMap<String, Option<ChainInstructions>>,
    /// Lower-case attachment basename → unique vault-relative path. Built lazily.
    file_index: Option<HashMap<String, Option<String>>>,
    /// The `questions:` rules; the inner `None` means they are off. Loaded
    /// lazily.
    questions: Option<Option<QuestionLookup>>,
    /// `None` while no label holds an agent.
    waits: Option<Waits<'a>>,
    /// The agent notes among the live notes, as absolute paths.
    agent_paths: Vec<PathBuf>,
    /// The logged runs that nobody has settled. Read by the first record.
    unsettled: Option<Rc<[logged::Unsettled]>>,
    warnings: Vec<String>,
}

/// Inventory of live notes: the same walk reconcile uses for task lines
/// (hidden, excluded, archive, and album-track folders skipped).
pub(crate) fn live_notes(root: &Path) -> Result<Vec<PathBuf>, RequestError> {
    if !root.is_dir() {
        return Err(RequestError::refused(
            "vault_missing",
            format!("vault directory does not exist: {}", root.display()),
        ));
    }
    let mut paths =
        task_status_hooks::markdown_files(root).map_err(|error| {
            RequestError::io(format!("scan vault {}: {error}", root.display()))
        })?;
    paths.sort();
    Ok(paths)
}

#[cfg(test)]
thread_local! {
    /// How often this thread listed a `done/` archive for requests.
    pub(super) static ARCHIVE_LISTINGS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Index of the notes in the `done/` archive, which [`live_notes`] skips.
fn archived_notes(root: &Path) -> Result<NoteIndex, RequestError> {
    #[cfg(test)]
    ARCHIVE_LISTINGS.with(|count| count.set(count.get() + 1));
    let paths = task_status_hooks::archived_markdown_files(root)
        .map_err(|error| RequestError::io(format!("read done/: {error}")))?;
    Ok(NoteIndex::from_paths(
        paths.iter().map(|path| relative_of(root, path)),
    ))
}

fn relative_of(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

pub(crate) fn slash_path(path: &Path) -> String {
    path.components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
}

impl<'a> Vault<'a> {
    fn new(
        notes: Notes<'a>,
        settings: &'a NoteTaskSettings,
        agents_folder: &'a str,
        paths: &[PathBuf],
        machine_routing: MachineRouting,
    ) -> Self {
        let root = notes.root();
        Self {
            root,
            notes,
            texts: HashMap::new(),
            reports: reports::Reports::new(root),
            settings,
            agents_folder,
            machine_routing,
            note_index: NoteIndex::from_paths(
                paths.iter().map(|path| relative_of(root, path)),
            ),
            archive_index: None,
            label_prefs: None,
            mail_resolver: VaultLinkResolver::new(root),
            mail_notes: HashMap::new(),
            today: bob_env::current_datetime().date(),
            ids: None,
            chain_cache: HashMap::new(),
            instructions: HashMap::new(),
            file_index: None,
            questions: None,
            waits: None,
            agent_paths: logged::agent_paths(root, agents_folder, paths),
            unsettled: None,
            warnings: Vec::new(),
        }
    }

    fn note_text(&mut self, path: &Path) -> Result<Rc<str>, String> {
        self.texts
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                self.notes
                    .read(path)
                    .map(Rc::from)
                    .map_err(|error| error.to_string())
            })
            .clone()
    }

    /// Targeted reads have already checked and read the task's residence.
    fn remember_text(&mut self, path: &Path, contents: String) -> Rc<str> {
        let text = Rc::<str>::from(contents);
        self.texts.insert(path.to_path_buf(), Ok(text.clone()));
        text
    }

    /// Resolve a note name to a live note or, only when none matches, to one
    /// in the `done/` archive. Writers never call this: they resolve among
    /// the live notes alone, so an archived task stays read-only.
    fn resolve_note(
        &mut self,
        from: Option<&Path>,
        name: &str,
    ) -> Result<LinkResolution, RequestError> {
        let live = self.note_index.resolve_detailed(from, name);
        if live != LinkResolution::Missing {
            return Ok(live);
        }
        let root = self.root;
        self.archive_index
            .get_or_insert_with(|| archived_notes(root))
            .as_ref()
            .map(|index| index.resolve_detailed(from, name))
            .map_err(Clone::clone)
    }

    /// The question state of `task`, or `None` for any other task. A broken
    /// `questions:` block warns once and reads as off.
    fn question(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        task: &NoteTask,
    ) -> Option<RequestQuestion> {
        let root = self.root;
        let warnings = &mut self.warnings;
        self.questions
            .get_or_insert_with(|| {
                QuestionLookup::load(root).unwrap_or_else(|error| {
                    warnings.push(error);
                    None
                })
            })
            .as_mut()?
            .request_question(
                &self.note_index,
                relative,
                &note.lines,
                &note.scan,
                task.line_index,
            )
    }

    /// Load the cached facts namespace over `paths`, reporting unreadable
    /// notes as warnings.
    fn load_facts(&mut self, paths: &[PathBuf]) -> BTreeMap<String, NoteFacts> {
        let (facts, errors) = read_facts(self.notes, self.settings, paths);
        self.warnings.extend(errors);
        let mut ids = HashMap::<String, bool>::new();
        for fact in facts.values() {
            for (id, open) in &fact.ids {
                *ids.entry(id.clone()).or_default() |= *open;
            }
        }
        self.ids = Some(ids);
        facts
    }
}

/// The facts of every note in `paths`, and a warning for each one that cannot
/// be read.
fn read_facts(
    notes: Notes<'_>,
    settings: &NoteTaskSettings,
    paths: &[PathBuf],
) -> (BTreeMap<String, NoteFacts>, Vec<String>) {
    let mut fingerprint = FACTS_INPUT.to_vec();
    fingerprint.extend_from_slice(format!("{settings:?}").as_bytes());
    // Capture rechecks the on-disk facts under a staged overlay on
    // every preview. Fill the cache once and leave refreshes to dispatch.
    let policy = if notes.staged.is_some() {
        vault_cache::CacheWrite::ColdOnly
    } else {
        vault_cache::CacheWrite::Refresh
    };
    let loaded = vault_cache::load_namespace_with_policy(
        notes.root(),
        paths,
        FACTS_NAMESPACE,
        FACTS_SCHEMA,
        &fingerprint,
        policy,
        |path, _relative, bytes| {
            let contents = std::str::from_utf8(bytes).map_err(|error| {
                CacheError::new(
                    path,
                    io::Error::new(io::ErrorKind::InvalidData, error),
                )
            })?;
            Ok(vec![note_facts(contents, settings)])
        },
    );
    let (facts, errors) = match loaded {
        Ok(loaded) => loaded,
        Err(error) => (BTreeMap::new(), vec![error]),
    };
    let warnings = errors
        .into_iter()
        .map(|error| {
            let relative = slash_path(&relative_of(notes.root(), &error.path));
            format!("{relative}: {}", error.error)
        })
        .collect();
    let mut facts: BTreeMap<String, NoteFacts> = facts
        .into_iter()
        .filter_map(|(path, mut list)| list.pop().map(|fact| (path, fact)))
        .collect();
    // The cache knows the files. What is queued never gets into it.
    for (path, contents) in notes.changed() {
        if let Some(fact) = facts.get_mut(path) {
            *fact = note_facts(contents, settings);
        }
    }
    (facts, warnings)
}

fn note_facts(contents: &str, settings: &NoteTaskSettings) -> NoteFacts {
    let scan = (contains_ascii_ci(contents, "#agent")
        || may_open_sase_block(contents))
    .then(|| note_tasks::scan(contents, settings));
    let mut facts = NoteFacts {
        ids: task_ids(contents, settings, scan.as_ref()),
        ..NoteFacts::default()
    };
    if let Some(scan) = &scan {
        let lines = note_lines(contents);
        for task in scan.tasks() {
            facts.tagged |= is_request(&lines, task);
            facts.untagged_block |= owns_untagged_block(&lines, scan, task);
        }
    }
    facts
}

/// Whether some line could open a `sase` fence. Most notes have none, and
/// then nothing has to parse them.
fn may_open_sase_block(contents: &str) -> bool {
    contents.lines().any(|line| {
        [("```", '`'), ("~~~", '~')].into_iter().any(|(run, mark)| {
            line.find(run).is_some_and(|start| {
                sase_opener::is_sase_info(
                    line[start..].trim_start_matches(mark),
                )
            })
        })
    })
}

/// Every Tasks `[id::]` in a note, with whether its task is open.
fn task_ids(
    contents: &str,
    settings: &NoteTaskSettings,
    scan: Option<&NoteTaskScan>,
) -> Vec<(String, bool)> {
    if !contents.contains("id::") {
        return Vec::new();
    }
    let tasks = match scan {
        Some(scan) => task_status_hooks::parse_tasks_indexed(
            contents,
            settings,
            &scan.markdown,
        ),
        None => task_status_hooks::parse_tasks(contents, settings),
    };
    tasks
        .into_iter()
        .filter_map(|task| {
            let open = !Lane::of(task.status, task.status_type).is_closed();
            task.task_id.map(|id| (id, open))
        })
        .collect()
}

/// Whether an open task in this note has the Tasks `[id::]` `id`.
pub(crate) fn has_open_id(
    contents: &str,
    settings: &NoteTaskSettings,
    id: &str,
) -> bool {
    contents.contains(id)
        && task_ids(contents, settings, None)
            .iter()
            .any(|(known, open)| known == id && *open)
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

/// A live (not closed) task whose own line carries a family tag.
fn is_request(lines: &[&str], task: &NoteTask) -> bool {
    !task_lane(task).is_closed()
        && lines
            .get(task.line_index)
            .is_some_and(|line| !agent_tags::line_tags(line).is_empty())
}

/// A live task that owns a `sase` block, readable or not, but whose own line
/// carries no family tag. Never true for a [request](is_request).
fn owns_untagged_block(
    lines: &[&str],
    scan: &NoteTaskScan,
    task: &NoteTask,
) -> bool {
    !task_lane(task).is_closed()
        && *scan.sase_block(task.line_index) != SaseBlock::Absent
        && lines
            .get(task.line_index)
            .is_some_and(|line| agent_tags::line_tags(line).is_empty())
}

/// Logical lines (line endings dropped), indexed like `note_tasks::scan`.
fn note_lines(contents: &str) -> Vec<&str> {
    contents
        .split_inclusive('\n')
        .map(|segment| {
            let text = segment.strip_suffix('\n').unwrap_or(segment);
            text.strip_suffix('\r').unwrap_or(text)
        })
        .collect()
}

/// Scan the vault for every live tagged task that nobody has claimed.
pub(crate) fn scan_requests<'a>(
    notes: impl Into<Notes<'a>>,
    agents_folder: &str,
    rule: &WaitRule,
) -> Result<RequestScan, RequestError> {
    scan(notes.into(), agents_folder, rule, false)
}

/// [`scan_requests`] plus every live task that owns a `sase` block without
/// being tagged. Such a record has no `mode`.
pub(crate) fn scan_requests_and_blocks<'a>(
    notes: impl Into<Notes<'a>>,
    agents_folder: &str,
    rule: &WaitRule,
) -> Result<RequestScan, RequestError> {
    scan(notes.into(), agents_folder, rule, true)
}

fn scan(
    notes: Notes<'_>,
    agents_folder: &str,
    rule: &WaitRule,
    with_blocks: bool,
) -> Result<RequestScan, RequestError> {
    let root = notes.root();
    let settings = note_tasks::read_settings(root);
    let paths = live_notes(root)?;
    let routing = MachineRouting::load()
        .map_err(|error| RequestError::refused(error.code, error.message))?;
    let mut vault =
        Vault::new(notes, &settings, agents_folder, &paths, routing)
            .holding(rule);
    let facts = vault.load_facts(&paths);
    let mut requests = Vec::new();
    let mut untagged = Vec::new();
    for (relative, fact) in &facts {
        if !(fact.tagged || with_blocks && fact.untagged_block) {
            continue;
        }
        let relative = PathBuf::from(relative);
        let contents = match vault.note_text(&relative) {
            Ok(contents) => contents,
            Err(error) => {
                vault
                    .warnings
                    .push(format!("{}: {error}", slash_path(&relative)));
                continue;
            }
        };
        let note = NoteView::new(&contents, &settings);
        for task in note.scan.tasks() {
            if is_request(&note.lines, task) {
                requests.push(vault.record(&relative, &note, task));
            } else if with_blocks
                && owns_untagged_block(&note.lines, &note.scan, task)
            {
                untagged.push(vault.record(&relative, &note, task));
            }
        }
    }
    sort_by_place(&mut requests);
    let mut warnings = vault.warnings;
    // An untagged task asks for nothing, so no answer can be about it.
    notes.leave_out_answered(&mut requests, &mut warnings);
    if !untagged.is_empty() {
        requests.append(&mut untagged);
        sort_by_place(&mut requests);
    }
    Ok(RequestScan { requests, warnings })
}

fn sort_by_place(requests: &mut [Request]) {
    requests.sort_by(|left, right| {
        left.residence
            .cmp(&right.residence)
            .then(left.line.cmp(&right.line))
    });
}

/// Which notes a `--task` locator may name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Live,
    /// The `done/` archive too, when no live note matches.
    Archive,
}

/// The record for exactly one task named by `locator`, tagged or not, live or
/// archived.
pub(crate) fn request_for_task<'a>(
    notes: impl Into<Notes<'a>>,
    agents_folder: &str,
    rule: &WaitRule,
    locator: &str,
) -> Result<(Request, Vec<String>), RequestError> {
    let notes = notes.into();
    located_request(notes, agents_folder, rule, locator, Reach::Archive, false)
        .map(|(request, _, warnings)| (request, warnings))
}

/// [`request_for_task`] among the live notes only, for the guarded file reads.
fn live_request_for_task(
    notes: Notes<'_>,
    agents_folder: &str,
    rule: &WaitRule,
    locator: &str,
) -> Result<(Request, Vec<String>), RequestError> {
    located_request(notes, agents_folder, rule, locator, Reach::Live, false)
        .map(|(request, _, warnings)| (request, warnings))
}

/// [`request_for_task`] plus every email the task links, read from the same
/// text as the record.
pub(crate) fn request_with_mail<'a>(
    notes: impl Into<Notes<'a>>,
    agents_folder: &str,
    rule: &WaitRule,
    locator: &str,
) -> Result<(Request, Vec<MailEntry>, Vec<String>), RequestError> {
    let notes = notes.into();
    located_request(notes, agents_folder, rule, locator, Reach::Archive, true)
}

fn located_request(
    notes: Notes<'_>,
    agents_folder: &str,
    rule: &WaitRule,
    locator: &str,
    reach: Reach,
    with_mail: bool,
) -> Result<(Request, Vec<MailEntry>, Vec<String>), RequestError> {
    let root = notes.root();
    let parsed = ParsedLocator::parse(locator)?;
    let settings = note_tasks::read_settings(root);
    let paths = live_notes(root)?;
    let routing = MachineRouting::load()
        .map_err(|error| RequestError::refused(error.code, error.message))?;
    let mut vault =
        Vault::new(notes, &settings, agents_folder, &paths, routing)
            .holding(rule);
    let found = match reach {
        Reach::Live => vault.note_index.resolve_detailed(None, parsed.note()),
        Reach::Archive => vault.resolve_note(None, parsed.note())?,
    };
    let (relative, contents) =
        read_located_note(notes, found, &parsed, &settings, &vault.note_index)?;
    let contents = vault.remember_text(&relative, contents);
    let note = NoteView::new(&contents, &settings);
    let task = parsed
        .find(&relative, &note, &settings)
        .map_err(|error| notes.explain(&parsed, error))?;
    if task_lane(task) == Lane::Blocked
        && !blocked_inputs(note.line(task.line_index), task)
            .0
            .is_empty()
    {
        vault.load_facts(&paths);
    }
    let record = vault.record(&relative, &note, task);
    let mail = if with_mail {
        let owned = note.request_rows(task.line_index);
        vault
            .mail_links(&relative, &note, task, &owned)
            .into_iter()
            .map(|link| vault.mail_entry(link))
            .collect()
    } else {
        Vec::new()
    };
    Ok((record, mail, vault.warnings))
}

#[derive(Debug, Clone)]
struct TaskImageCandidate {
    snapshot_path: String,
    raw_targets: Vec<String>,
    positions: Vec<ExportPosition>,
}

fn task_image_candidates(
    notes: Notes<'_>,
    agents_folder: &str,
    request: &Request,
    resolved: &ResolvedTask,
) -> Vec<TaskImageCandidate> {
    let settings = note_tasks::read_settings(notes.root());
    let note = NoteView::new(&resolved.contents, &settings);
    let owned = note.request_rows(resolved.task.line_index);
    let mut vault = Vault::new(
        notes,
        &settings,
        agents_folder,
        &[],
        MachineRouting::default(),
    );
    let mut candidates: Vec<TaskImageCandidate> = Vec::new();
    let mut add_line = |line: &str,
                        kind: &'static str,
                        position: usize,
                        source_line: usize| {
        for (embed_position, embed) in
            image_embeds(line).into_iter().enumerate()
        {
            let snapshot_path = vault.resolve_image(&embed.target);
            let candidate = if let Some(candidate) = candidates
                .iter_mut()
                .find(|candidate| candidate.snapshot_path == snapshot_path)
            {
                candidate
            } else {
                candidates.push(TaskImageCandidate {
                    snapshot_path,
                    raw_targets: Vec::new(),
                    positions: Vec::new(),
                });
                candidates.last_mut().expect("just inserted candidate")
            };
            candidate.raw_targets.push(embed.raw_target);
            candidate.positions.push(ExportPosition {
                owner_kind: kind,
                owner_position: position,
                embed_position: embed_position + 1,
                line: notes.file_line(&resolved.relative, source_line) + 1,
            });
        }
    };
    add_line(
        note.line(resolved.task.line_index),
        "title",
        1,
        resolved.task.line_index,
    );

    let mut note_position = 0;
    let mut req_position = 0;
    let mut checklist_position = 0;
    for row in owned.iter().filter(|row| {
        matches!(
            row.role,
            AnatomyRole::Note | AnatomyRole::Req | AnatomyRole::Checklist
        )
    }) {
        let line = note.line(row.line_index);
        let (kind, position) = match row.role {
            AnatomyRole::Note if list_item_body(line).is_some() => {
                note_position += 1;
                ("note", note_position)
            }
            AnatomyRole::Req => {
                req_position += 1;
                ("requirement", req_position)
            }
            AnatomyRole::Checklist => {
                checklist_position += 1;
                ("checklist", checklist_position)
            }
            _ => continue,
        };
        add_line(line, kind, position, row.line_index);
    }

    // Keep the collector tied to the established public snapshot ordering.
    candidates.retain(|candidate| {
        request.snapshot.images.contains(&candidate.snapshot_path)
    });
    candidates
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImageTarget {
    /// The target used by the existing byte-free snapshot projection.
    target: String,
    /// The source spelling, before percent decoding or path cleanup.
    raw_target: String,
    /// The decoded path that would be opened for an authorized image read.
    decoded_target: String,
}

fn image_target(raw_target: &str) -> ImageTarget {
    ImageTarget {
        target: raw_target.to_owned(),
        raw_target: raw_target.to_owned(),
        decoded_target: percent_decode(raw_target),
    }
}

fn resolve_export_image(
    root: &Path,
    target: &ImageTarget,
) -> Result<PathBuf, RequestError> {
    validate_export_target(&target.raw_target)?;
    validate_export_target(&target.decoded_target)?;
    if target.decoded_target.contains("://")
        || target.decoded_target.starts_with("data:")
    {
        return Err(RequestError::refused(
            "image_not_local",
            "remote and data image targets cannot be read by this command",
        ));
    }
    let relative = safe_relative_export_target(&target.decoded_target)?;
    let contains_directory = relative.contains('/');
    let direct = root.join(&relative);
    let selected = if contains_directory || direct.is_file() {
        direct
    } else {
        let basename = Path::new(&relative)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_lowercase();
        let paths = vault_cache::inventory(
            root,
            |name| {
                !name.to_string_lossy().starts_with('.')
                    && !crate::native::is_always_excluded_note_directory_name(
                        name,
                    )
            },
            |path| is_image_path(&path.to_string_lossy()),
        )
        .map_err(|error| {
            RequestError::io(format!("scan image files: {error:?}"))
        })?;
        let matching: Vec<_> = paths
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.to_lowercase() == basename)
            })
            .collect();
        match matching.as_slice() {
            [path] => path.clone(),
            [] => {
                return Err(RequestError::refused(
                    "image_not_found",
                    "the task image does not resolve to a vault file",
                ));
            }
            _ => {
                return Err(RequestError::refused(
                    "image_ambiguous",
                    "the task image basename matches more than one vault file",
                ));
            }
        }
    };
    let root_canonical = root.canonicalize().map_err(|error| {
        RequestError::io(format!("resolve vault root: {error}"))
    })?;
    let canonical = selected.canonicalize().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            RequestError::refused(
                "image_not_found",
                "the task image is missing",
            )
        } else {
            RequestError::io(format!("resolve task image: {error}"))
        }
    })?;
    if !canonical.starts_with(&root_canonical) {
        return Err(RequestError::refused(
            "image_path_invalid",
            "the task image resolves outside the Bob vault",
        ));
    }
    let canonical_relative = canonical
        .strip_prefix(&root_canonical)
        .unwrap_or(&canonical);
    if canonical_relative.components().any(|component| {
        let name = component.as_os_str().to_string_lossy();
        name.starts_with('.')
            || crate::native::is_always_excluded_note_directory_name(
                component.as_os_str(),
            )
    }) {
        return Err(RequestError::refused(
            "image_path_invalid",
            "the task image resolves inside a hidden or excluded vault path",
        ));
    }
    let metadata = fs::metadata(&canonical).map_err(|error| {
        RequestError::io(format!("stat task image: {error}"))
    })?;
    if !metadata.is_file() {
        return Err(RequestError::refused(
            "image_not_regular",
            "the task image target is not a regular file",
        ));
    }
    Ok(canonical)
}

fn validate_export_target(raw: &str) -> Result<(), RequestError> {
    let invalid = || {
        RequestError::refused(
            "image_path_invalid",
            "the task image target has an absolute, hidden, or traversing path",
        )
    };
    if raw.is_empty()
        || raw.contains('\0')
        || raw.starts_with('/')
        || raw.starts_with('\\')
    {
        return Err(invalid());
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(invalid());
    }
    let normalized = raw.replace('\\', "/");
    let mut segments = normalized.split('/').peekable();
    while matches!(segments.peek(), Some(&".")) {
        segments.next();
    }
    for segment in segments {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.starts_with('.')
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn safe_relative_export_target(raw: &str) -> Result<String, RequestError> {
    let mut path = raw.replace('\\', "/");
    while let Some(stripped) = path.strip_prefix("./") {
        path = stripped.to_owned();
    }
    validate_export_target(&path)?;
    Ok(path)
}

/// Normalize a `--note` path to a clean vault-relative Markdown path.
///
/// Rejects an empty, absolute, or NUL-bearing path, any `.`, `..`, or empty
/// segment (parent traversal), and any hidden segment, with
/// `invalid_locator`. Appends `.md` when the path does not name one.
fn normalize_note_arg(raw: &str) -> Result<String, RequestError> {
    let invalid = |detail: String| {
        RequestError::refused(
            "invalid_locator",
            format!("`{raw}` is not a vault-relative note path: {detail}"),
        )
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalid("the path is empty".to_owned()));
    }
    if trimmed.contains('\0') {
        return Err(invalid("the path contains a NUL byte".to_owned()));
    }
    if trimmed.contains('#') {
        return Err(invalid(
            "the path must not carry a `#` fragment".to_owned(),
        ));
    }
    let mut path = trimmed.replace('\\', "/");
    while let Some(stripped) = path.strip_prefix("./") {
        path = stripped.to_owned();
    }
    if path.is_empty() {
        return Err(invalid("the path is empty".to_owned()));
    }
    if path.starts_with('/') {
        return Err(invalid("the path is not vault-relative".to_owned()));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(invalid(
                "the path must be clean (no `.`, `..`, or `//`)".to_owned(),
            ));
        }
        if segment.starts_with('.') {
            return Err(invalid(
                "the path must not name a hidden file or folder".to_owned(),
            ));
        }
    }
    if !path.ends_with(".md") {
        path.push_str(".md");
    }
    Ok(path)
}

/// The record for the task on line `line` (1-based) of `note`, tagged or not.
///
/// The line is one of the file. Whoever names it is looking at that, not at
/// what is queued.
pub(crate) fn request_for_note_line<'a>(
    notes: impl Into<Notes<'a>>,
    agents_folder: &str,
    rule: &WaitRule,
    note_raw: &str,
    line: usize,
) -> Result<(Request, Vec<String>), RequestError> {
    let notes = notes.into();
    let root = notes.root();
    let normalized = normalize_note_arg(note_raw)?;
    let settings = note_tasks::read_settings(root);
    let paths = live_notes(root)?;
    let routing = MachineRouting::load()
        .map_err(|error| RequestError::refused(error.code, error.message))?;
    let mut vault =
        Vault::new(notes, &settings, agents_folder, &paths, routing)
            .holding(rule);
    let requested_path = root.join(&normalized);
    let root_canon = root.canonicalize().map_err(|error| {
        RequestError::io(format!(
            "canonicalize vault {}: {error}",
            root.display()
        ))
    })?;
    let target_canon = requested_path.canonicalize().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            RequestError::refused(
                "task_not_found",
                format!("no live note matches `{normalized}`"),
            )
        } else {
            RequestError::io(format!("canonicalize {normalized}: {error}"))
        }
    })?;
    // Resolve the path before reading so a symlink cannot redirect the read
    // outside the vault, including when the vault root itself is a symlink.
    if !target_canon.starts_with(&root_canon) {
        return Err(RequestError::refused(
            "invalid_locator",
            format!("`{note_raw}` resolves outside the vault"),
        ));
    }
    // A contained path can still be hidden, excluded, archived, or otherwise
    // absent from the ordinary live-note inventory. Compare canonical paths
    // so an alias cannot bypass that inventory check. Read the canonical file
    // only after both checks; never reopen the unchecked user-supplied alias.
    let relative = paths
        .iter()
        .find(|path| {
            path.canonicalize()
                .is_ok_and(|candidate| candidate == target_canon)
        })
        .map(|path| relative_of(root, path))
        .ok_or_else(|| {
            RequestError::refused(
                "task_not_found",
                format!("no live note matches `{normalized}`"),
            )
        })?;
    let contents = match notes.read_at(&relative, &target_canon) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(RequestError::refused(
                "task_not_found",
                format!("no live note matches `{normalized}`"),
            ));
        }
        Err(error) => {
            return Err(RequestError::io(format!(
                "read {normalized}: {error}"
            )));
        }
    };
    let contents = vault.remember_text(&relative, contents);
    let note = NoteView::new(&contents, &settings);
    let task = match line
        .checked_sub(1)
        .and_then(|index| notes.line_from_file(&relative, index))
        .and_then(|index| note.scan.task_at(index))
    {
        Some(task) => task,
        None => {
            return Err(RequestError::refused(
                "not_a_task",
                format!("line {line} in {normalized} is not a task"),
            ));
        }
    };
    if task_lane(task) == Lane::Blocked
        && !blocked_inputs(note.line(task.line_index), task)
            .0
            .is_empty()
    {
        vault.load_facts(&paths);
    }
    let record = vault.record(&relative, &note, task);
    Ok((record, vault.warnings))
}

/// One task resolved from a `--task` locator for a writer.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedTask {
    /// Vault-relative path of the residence note.
    pub(crate) relative: PathBuf,
    /// The residence note's bytes as read.
    pub(crate) contents: String,
    pub(crate) task: NoteTask,
    pub(crate) scan: NoteTaskScan,
    /// Index of the notes that were searched, for building links to the
    /// residence.
    pub(crate) note_index: NoteIndex,
}

impl ResolvedTask {
    /// The task's lane.
    pub(crate) fn lane(&self) -> Lane {
        task_lane(&self.task)
    }
}

/// Resolve `locator` (every form `--task` accepts) to its live task.
pub(crate) fn resolve_task<'a>(
    notes: impl Into<Notes<'a>>,
    settings: &NoteTaskSettings,
    locator: &str,
) -> Result<ResolvedTask, RequestError> {
    let notes = notes.into();
    resolve_task_among(notes, settings, locator, &live_notes(notes.root())?)
}

/// [`resolve_task`] among the notes at the absolute `paths` only.
pub(crate) fn resolve_task_among<'a>(
    notes: impl Into<Notes<'a>>,
    settings: &NoteTaskSettings,
    locator: &str,
    paths: &[PathBuf],
) -> Result<ResolvedTask, RequestError> {
    let notes = notes.into();
    let root = notes.root();
    let note_index =
        NoteIndex::from_paths(paths.iter().map(|path| relative_of(root, path)));
    resolve_task_indexed(notes, settings, locator, note_index)
}

/// Resolve a task with a caller's freshly walked live-note index.
pub(crate) fn resolve_task_indexed(
    notes: Notes<'_>,
    settings: &NoteTaskSettings,
    locator: &str,
    note_index: NoteIndex,
) -> Result<ResolvedTask, RequestError> {
    let parsed = ParsedLocator::parse(locator)?;
    let found = note_index.resolve_detailed(None, parsed.note());
    let (relative, contents) =
        read_located_note(notes, found, &parsed, settings, &note_index)?;
    let (task, scan) = {
        let note = NoteView::new(&contents, settings);
        let task = parsed
            .find(&relative, &note, settings)
            .map_err(|error| notes.explain(&parsed, error))?;
        (task.clone(), note.scan)
    };
    Ok(ResolvedTask {
        relative,
        contents,
        task,
        scan,
        note_index,
    })
}

/// Exit status when a guarded task no longer matches what was read.
pub(crate) const EXIT_STALE_INTENT: i32 = 3;

/// What a guarded writer (`bob agents anchor`) read from a `requests`
/// record: the task's `intent_digest`, its residence `note_revision`, and
/// its twin `occurrence`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskGuard {
    pub(crate) intent_digest: String,
    pub(crate) revision: String,
    pub(crate) occurrence: usize,
}

/// Resolve `locator` to the live task `guard` describes, refusing when the
/// task changed since it was read.
///
/// When the residence note still has `guard.revision`, the locator resolves
/// exactly. When it changed, a block-ID locator still names its task, but
/// an id-less key (`path@hex8[~N]`) may now name another twin or nothing,
/// so the task is re-resolved inside the locator's note as the one whose
/// [`intent_digest`] and [`twin_occurrence`] match the guard. Either way
/// the task must be open (exit 2, `task_closed`) and its intent digest,
/// and for an id-less key its occurrence, must still match (exit 3,
/// `digest_mismatch`).
pub(crate) fn resolve_guarded_task<'a>(
    notes: impl Into<Notes<'a>>,
    settings: &NoteTaskSettings,
    agents_folder: &str,
    locator: &str,
    guard: &TaskGuard,
) -> Result<ResolvedTask, RequestError> {
    let notes = notes.into();
    let root = notes.root();
    let parsed = ParsedLocator::parse(locator)?;
    let paths = live_notes(root)?;
    let note_index =
        NoteIndex::from_paths(paths.iter().map(|path| relative_of(root, path)));
    let found = note_index.resolve_detailed(None, parsed.note());
    let (relative, contents) =
        read_located_note(notes, found, &parsed, settings, &note_index)?;
    let path = slash_path(&relative);
    let keyed = matches!(parsed, ParsedLocator::Keyed(_));
    let stale = |detail: String| RequestError {
        code: "digest_mismatch",
        message: format!(
            "the task at {path} changed since it was read ({detail}); read \
             it again with `bob agents requests` and anchor again"
        ),
        exit_code: EXIT_STALE_INTENT,
    };
    let (task, scan) = {
        let note = NoteView::new(&contents, settings);
        let occurrence = |task: &NoteTask| {
            twin_occurrence(&note.lines, &note.scan, task, agents_folder)
        };
        let task = if keyed && note_revision(&contents) != guard.revision {
            let twin = note.scan.tasks().iter().find(|task| {
                intent_digest(&contents, task, agents_folder, &note.scan)
                    == guard.intent_digest
                    && occurrence(task) == guard.occurrence
            });
            match twin {
                Some(task) => task,
                None => {
                    if let Ok(task) = parsed.find(&relative, &note, settings)
                        && task_lane(task).is_closed()
                    {
                        return Err(closed_task(&path, task));
                    }
                    return Err(stale(format!(
                        "no task has intent digest {} at occurrence {}",
                        guard.intent_digest, guard.occurrence
                    )));
                }
            }
        } else {
            parsed
                .find(&relative, &note, settings)
                .map_err(|error| notes.explain(&parsed, error))?
        };
        if task_lane(task).is_closed() {
            return Err(closed_task(&path, task));
        }
        let intent = intent_digest(&contents, task, agents_folder, &note.scan);
        if intent != guard.intent_digest {
            return Err(stale(format!(
                "line {}: expected intent digest {}, now {intent}",
                task.line_index + 1,
                guard.intent_digest
            )));
        }
        let now = occurrence(task);
        if keyed && now != guard.occurrence {
            return Err(stale(format!(
                "line {}: expected occurrence {}, now {now}",
                task.line_index + 1,
                guard.occurrence
            )));
        }
        (task.clone(), note.scan.clone())
    };
    Ok(ResolvedTask {
        relative,
        contents,
        task,
        scan,
        note_index,
    })
}

fn closed_task(path: &str, task: &NoteTask) -> RequestError {
    RequestError::refused(
        "task_closed",
        format!(
            "the task at {path} line {} is {}; only a live task can be \
             anchored",
            task.line_index + 1,
            task_lane(task).as_str()
        ),
    )
}

/// Read the note that the locator's name was `found` to mean.
fn read_located_note(
    notes: Notes<'_>,
    found: LinkResolution,
    parsed: &ParsedLocator,
    settings: &NoteTaskSettings,
    index: &NoteIndex,
) -> Result<(PathBuf, String), RequestError> {
    let relative = match found {
        LinkResolution::Found(path) => path,
        LinkResolution::Ambiguous => {
            return Err(RequestError::refused(
                "ambiguous_note",
                format!(
                    "`{}` matches more than one note; give its vault-relative path",
                    parsed.note()
                ),
            ));
        }
        LinkResolution::Missing => {
            let error = RequestError::refused(
                "task_not_found",
                format!("no live note matches `{}`", parsed.note()),
            );
            return Err(notes.explain(parsed, error));
        }
    };
    let read = |relative: &Path| {
        notes.read(relative).map_err(|error| {
            RequestError::io(format!("read {}: {error}", slash_path(relative)))
        })
    };
    let contents = read(&relative)?;
    // An id-less key is for a line of the note it names.
    let ParsedLocator::Block { block_id, .. } = parsed else {
        return Ok((relative, contents));
    };
    let holder = idea_notes::note_with_task(
        &relative,
        block_id,
        settings,
        |current, target| index.resolve_detailed(Some(current), target),
        |path| {
            if path == relative {
                Some(contents.clone())
            } else {
                notes.read(path).ok()
            }
        },
    )
    .map_err(|both| RequestError::refused(both.code(), both.to_string()))?;
    if holder == relative {
        return Ok((relative, contents));
    }
    let contents = read(&holder)?;
    Ok((holder, contents))
}

// ------------------------------------------------------------- locators

/// A `--task` locator: `note:block-id`, `[[note#^block-id]]`,
/// `path#^block-id`, or an id-less `path@hex8[~N]` stable key.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedLocator {
    Block { note: String, block_id: String },
    Keyed(TaskKey),
}

impl ParsedLocator {
    fn parse(value: &str) -> Result<Self, RequestError> {
        let value = value.trim();
        let invalid = || {
            RequestError::refused(
                "invalid_locator",
                format!(
                    "`{value}` is not a task locator; use note:block-id, \
                     [[note#^block-id]], or a stable key (path#^id or path@hex8)"
                ),
            )
        };
        let block = |note: &str, id: &str| {
            let note = note.trim();
            let id = id.trim();
            if note.is_empty()
                || id.is_empty()
                || id.chars().any(char::is_whitespace)
                || id.contains(['#', '^', '[', ']', '|'])
            {
                None
            } else {
                Some(Self::Block {
                    note: note.to_string(),
                    block_id: id.to_string(),
                })
            }
        };
        if let Some(inner) = value
            .strip_prefix("[[")
            .and_then(|rest| rest.strip_suffix("]]"))
        {
            let inner = inner.split('|').next().unwrap_or(inner);
            let (note, id) = inner.split_once("#^").ok_or_else(invalid)?;
            return block(note, id).ok_or_else(invalid);
        }
        if let Some((note, id)) = value.rsplit_once("#^") {
            return block(note, id).ok_or_else(invalid);
        }
        if let Some(key) = TaskKey::parse(value) {
            return Ok(Self::Keyed(key));
        }
        let (note, id) = value.rsplit_once(':').ok_or_else(invalid)?;
        block(note, id.strip_prefix('^').unwrap_or(id)).ok_or_else(invalid)
    }

    fn note(&self) -> &str {
        match self {
            Self::Block { note, .. } => note,
            Self::Keyed(key) => &key.note,
        }
    }

    fn find<'n>(
        &self,
        relative: &Path,
        note: &'n NoteView<'_>,
        settings: &NoteTaskSettings,
    ) -> Result<&'n NoteTask, RequestError> {
        let path = slash_path(relative);
        match self {
            Self::Block { block_id, .. } => match note.scan.by_block_id(block_id) {
                note_tasks::BlockIdLookup::Found(task) => Ok(task),
                note_tasks::BlockIdLookup::NotATask { line_index, excerpt } => {
                    Err(RequestError::refused(
                        "not_a_task",
                        format!(
                            "^{block_id} in {path} is not a task (line {}: {excerpt})",
                            line_index + 1
                        ),
                    ))
                }
                note_tasks::BlockIdLookup::Duplicate(count) => {
                    Err(RequestError::refused(
                        "ambiguous_task",
                        format!(
                            "block ID ^{block_id} appears {count} times in {path}; make it unique"
                        ),
                    ))
                }
                note_tasks::BlockIdLookup::Missing => Err(RequestError::refused(
                    "task_not_found",
                    format!("no task with block ID ^{block_id} in {path}"),
                )),
            },
            Self::Keyed(key) => {
                key.find(relative, &note.scan, settings).ok_or_else(|| {
                    RequestError::refused("task_not_found", key.missing(&path))
                })
            }
        }
    }
}

/// The stable key of a task that has no block ID: `note@hex8`, or
/// `note@hex8~N` for the Nth task in the note with the same text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskKey {
    /// The note as the caller names it.
    pub(crate) note: String,
    key: String,
}

impl TaskKey {
    /// `None` when `value` has no digest after its last `@`.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let (note, key) = value.trim().rsplit_once('@')?;
        let note = note.trim();
        (is_digest_key(key) && !note.is_empty()).then(|| Self {
            note: note.to_string(),
            key: key.to_string(),
        })
    }

    /// The task this key names in the note at `relative`.
    pub(crate) fn find<'n>(
        &self,
        relative: &Path,
        scan: &'n NoteTaskScan,
        settings: &NoteTaskSettings,
    ) -> Option<&'n NoteTask> {
        let wanted = format!("{}@{}", slash_path(relative), self.key);
        scan.tasks()
            .iter()
            .filter(|task| task.block_id.is_none())
            .find(|task| stable_key(relative, scan, task, settings) == wanted)
    }

    /// The refusal for a key that names no task in the note at `path`.
    pub(crate) fn missing(&self, path: &str) -> String {
        format!(
            "no task in {path} has stable key @{}; the line changed since \
             the key was read",
            self.key
        )
    }
}

fn is_digest_key(key: &str) -> bool {
    let (hex, ordinal) = match key.split_once('~') {
        Some((hex, ordinal)) => (hex, Some(ordinal)),
        None => (key, None),
    };
    hex.len() == 8
        && hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && ordinal.is_none_or(|ordinal| {
            !ordinal.is_empty()
                && ordinal.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// The stable task key Bob's other readers use for this task.
pub(crate) fn stable_key(
    relative: &Path,
    scan: &NoteTaskScan,
    task: &NoteTask,
    settings: &NoteTaskSettings,
) -> String {
    let ordinal = if task.block_id.is_some() {
        1
    } else {
        let mut ordinal = 0;
        for other in scan.tasks() {
            if other.block_id.is_none() && other.description == task.description
            {
                ordinal += 1;
            }
            if other.line_index == task.line_index {
                break;
            }
        }
        ordinal.max(1)
    };
    note_tasks::stable_task_key(
        relative,
        task.block_id.as_deref(),
        &task.description,
        &settings.global_filter,
        ordinal,
    )
}

// --------------------------------------------------------------- records

/// One note's text plus the parsed structures every record in it shares.
struct NoteView<'c> {
    contents: &'c str,
    lines: Vec<&'c str>,
    scan: NoteTaskScan,
    anatomy: Vec<AnatomyRow>,
    reqs: Vec<ReqNode>,
    todos: OnceCell<Vec<TaskTodos>>,
    /// Lines that no request asks for, whatever their role: every answer, and
    /// every refusal row that was filed as a note.
    unasked: BTreeSet<usize>,
}

impl<'c> NoteView<'c> {
    fn new(contents: &'c str, settings: &NoteTaskSettings) -> Self {
        let lines = crate::native::capture::line_spans(contents);
        let scan = note_tasks::scan(contents, settings);
        let reqs = task_reqs::forest_for_note(&lines, &scan, settings);
        let anatomy =
            task_anatomy::anatomy_for_note(&lines, &scan, &reqs, settings);
        let lines: Vec<&str> = lines.iter().map(|line| line.text).collect();
        let mut unasked = answer_lines(&lines, &scan);
        unasked.extend(filed_refusals(contents, &scan).into_keys());
        Self {
            contents,
            unasked,
            lines,
            scan,
            anatomy,
            reqs,
            todos: OnceCell::new(),
        }
    }

    /// The TODOs still in `task`. The first call reads the whole note once.
    fn todos(&self, task: &NoteTask) -> &[TodoItem] {
        self.todos
            .get_or_init(|| {
                task_todos::todos_for_note(
                    &self.lines,
                    &self.scan,
                    &self.reqs,
                    &self.anatomy,
                )
            })
            .iter()
            .find(|found| found.line_index == task.line_index)
            .map_or(&[], |found| &found.items)
    }

    fn line(&self, index: usize) -> &'c str {
        self.lines.get(index).copied().unwrap_or("")
    }

    /// Nothing in a tagged task's own block keeps its agent from starting:
    /// its lane, a retired tag, or a refusal that still stands. An open TODO
    /// does not count, because dispatch starts that task too.
    fn can_start(&self, task: &NoteTask) -> bool {
        let tags = agent_tags::line_tags(self.line(task.line_index));
        let is_refused = self.anatomy.iter().any(|row| {
            row.owner_line == task.line_index
                && row.kind == Some(WarningKind::Agent.name())
        });
        task_lane(task).is_eligible()
            && tags.iter().all(|tag| tag.tag == agent_tags::AGENT_TAG)
            && !is_refused
    }

    /// The rows a request on the task at `task_line` carries: everything it
    /// owns except its answer and filed refusal rows.
    fn request_rows(&self, task_line: usize) -> Vec<&AnatomyRow> {
        self.anatomy
            .iter()
            .filter(|row| {
                row.owner_line == task_line
                    && !self.unasked.contains(&row.line_index)
            })
            .collect()
    }
}

impl Vault<'_> {
    fn record(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        task: &NoteTask,
    ) -> Request {
        let line = note.line(task.line_index);
        let lane = task_lane(task);
        let archived = is_archive_path(relative);
        let owned = note.request_rows(task.line_index);
        let links = line_links(line);
        let agent_prefix = format!("{}/", self.agents_folder);
        let agent_links = links
            .iter()
            .filter(|link| {
                !link.embed && link.target.starts_with(&agent_prefix)
            })
            .map(|link| AgentLink {
                target: link.target.clone(),
                stem: link
                    .target
                    .rsplit('/')
                    .next()
                    .unwrap_or(&link.target)
                    .trim_end_matches(".md")
                    .to_string(),
                alias: link.alias.clone(),
            })
            .collect();
        let flags = Flags {
            gmail: !self.mail_links(relative, note, task, &owned).is_empty(),
            recurring: REPEAT_FIELD_RE.is_match(line),
            prj_line: task.block_id.as_deref() == Some("prj"),
        };
        let blocked_reason =
            (lane == Lane::Blocked).then(|| self.blocked_reason(task, line));
        let todos = note.todos(task);
        let waits_for = self.waits_for(relative, note, task);
        let is_held = waits_for
            .as_deref()
            .is_some_and(|it| !unfinished(it).is_empty());
        let mut parent_chain = self.parent_chain(relative, Some(note.contents));
        self.add_instructions(&mut parent_chain, note);
        let mut request = Request {
            locator: stable_key(relative, &note.scan, task, self.settings),
            block_id: task.block_id.clone(),
            residence: slash_path(relative),
            line: task.line_index + 1,
            digest: block_digest(note.contents, task, &note.scan),
            occurrence: twin_occurrence(
                &note.lines,
                &note.scan,
                task,
                self.agents_folder,
            ),
            note_revision: note_revision(note.contents),
            intent_digest: intent_digest(
                note.contents,
                task,
                self.agents_folder,
                &note.scan,
            ),
            lane: lane.as_str(),
            status_symbol: task.status_symbol.to_string(),
            blocked_reason,
            eligible: lane.is_eligible() && !archived,
            archived,
            mode: agent_tags::request_mode(line),
            parent_chain,
            machine: self
                .machine_routing
                .for_block(note.scan.sase_block(task.line_index)),
            sase_block: SaseBlockRecord::from(
                note.scan.sase_block(task.line_index),
            ),
            todo_count: todos.len(),
            todos: todos.iter().map(RequestTodo::from).collect(),
            snapshot: self.snapshot(relative, note, task, &owned),
            flags,
            agent_links,
            logged_runs: self.logged_runs(relative, note, task),
            question: self.question(relative, note, task),
            waits_for,
            queued: false,
            starts_now: note.can_start(task) && !is_held,
        };
        self.notes.locate_in_file(relative, &mut request);
        request
    }

    /// The blocked-marks reason key (`docs/blocked-marks.md`), in winner
    /// order `dep`, `prj`, `awaiting`, then a date hold (`repeat`,
    /// `priority`, `date`); `stale` when every input is known and none
    /// holds; `unknown` when a prerequisite id resolves to no task.
    fn blocked_reason(&mut self, task: &NoteTask, line: &str) -> &'static str {
        let (depends_on, scheduled) = blocked_inputs(line, task);
        let mut dependency_unknown = false;
        if !depends_on.is_empty() {
            let ids = self.ids.get_or_insert_with(HashMap::new);
            let mut open = false;
            for id in &depends_on {
                match ids.get(id) {
                    Some(true) => open = true,
                    Some(false) => {}
                    None => dependency_unknown = true,
                }
            }
            if open {
                return "dep";
            }
        }
        if dependency_unknown {
            return "unknown";
        }
        if has_exact_tag(line, "#prj_is_blocked") {
            return "prj";
        }
        let future = scheduled.is_some_and(|date| date > self.today);
        if !future {
            return "stale";
        }
        if has_exact_tag(line, "#awaiting_reply") {
            "awaiting"
        } else if REPEAT_FIELD_RE.is_match(line) {
            "repeat"
        } else if LADDER_PRIORITY_RE.is_match(line) {
            "priority"
        } else {
            "date"
        }
    }

    fn parent_chain(
        &mut self,
        residence: &Path,
        contents: Option<&str>,
    ) -> Vec<ChainEntry> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut current = residence.to_path_buf();
        let mut text = contents;
        while chain.len() < MAX_CHAIN_DEPTH && seen.insert(current.clone()) {
            self.read_chain_note(&current, text.take());
            let Some(note) = self.chain_note(&current) else {
                break;
            };
            chain.push(note.entry.clone());
            let Some(target) = note.parent.clone() else {
                break;
            };
            match self.note_index.resolve_detailed(Some(&current), &target) {
                LinkResolution::Found(path) => current = path,
                LinkResolution::Ambiguous => {
                    self.warnings.push(format!(
                        "{}: parent [[{target}]] matches more than one note; \
                         parent_chain stops here",
                        slash_path(&current)
                    ));
                    break;
                }
                LinkResolution::Missing => {
                    self.warnings.push(format!(
                        "{}: parent [[{target}]] matches no live note; \
                         parent_chain stops here",
                        slash_path(&current)
                    ));
                    break;
                }
            }
        }
        chain
    }

    /// Read a note for the walk, once.
    fn read_chain_note(&mut self, relative: &Path, contents: Option<&str>) {
        if self.chain_cache.contains_key(relative) {
            return;
        }
        let note =
            contents
                .map(|text| chain_note_of(relative, text))
                .or_else(|| {
                    self.note_text(relative)
                        .ok()
                        .map(|text| chain_note_of(relative, &text))
                });
        self.chain_cache.insert(relative.to_path_buf(), note);
    }

    /// A note some walk has read.
    fn chain_note(&self, relative: &Path) -> Option<&ChainNote> {
        self.chain_cache.get(relative)?.as_ref()
    }

    fn snapshot_images(
        &mut self,
        note: &NoteView<'_>,
        line: &str,
        owned: &[&AnatomyRow],
    ) -> Vec<String> {
        let mut images = Vec::new();
        let rows = owned
            .iter()
            .filter(|row| {
                matches!(
                    row.role,
                    AnatomyRole::Note
                        | AnatomyRole::Req
                        | AnatomyRole::Checklist
                )
            })
            .map(|row| note.line(row.line_index));
        for text in std::iter::once(line).chain(rows) {
            for target in image_targets(text) {
                let resolved = self.resolve_image(&target);
                if !images.contains(&resolved) {
                    images.push(resolved);
                }
            }
        }
        images
    }

    /// A vault-relative image path: the target as written when it exists,
    /// else the unique vault file with that basename, else as written.
    fn resolve_image(&mut self, target: &str) -> String {
        let cleaned = target.trim_start_matches("./").trim_start_matches('/');
        if cleaned.contains('/') || self.root.join(cleaned).is_file() {
            return cleaned.to_string();
        }
        let root = self.root;
        let index = self.file_index.get_or_insert_with(|| file_index(root));
        match index.get(&cleaned.to_lowercase()) {
            Some(Some(path)) => path.clone(),
            _ => cleaned.to_string(),
        }
    }
}

/// The task line's `dependsOn` ids and `scheduled` date, read the way
/// reconcile reads them.
fn blocked_inputs(
    line: &str,
    task: &NoteTask,
) -> (Vec<String>, Option<chrono::NaiveDate>) {
    hold_inputs(line, task.block_id.as_deref())
}

/// [`blocked_inputs`] for a caller that has the line and its block ID.
pub(super) fn hold_inputs(
    line: &str,
    block_id: Option<&str>,
) -> (Vec<String>, Option<chrono::NaiveDate>) {
    let body = list_item_body(line)
        .and_then(|rest| rest.split_once("] ").map(|(_, body)| body))
        .unwrap_or(line);
    let metadata = task_status_hooks::task_metadata(body, block_id);
    (metadata.depends_on, metadata.scheduled)
}

fn has_exact_tag(line: &str, tag: &str) -> bool {
    line.split_whitespace().any(|token| token == tag)
}

fn chain_note_of(relative: &Path, contents: &str) -> ChainNote {
    let stem = relative
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_string();
    let frontmatter = parse_frontmatter(contents);
    let (kind, aliases, sase_project, parent) = match frontmatter.as_ref() {
        Some(frontmatter) => {
            let kind = if frontmatter_is_album(frontmatter) {
                "album"
            } else if frontmatter_is_project(frontmatter) {
                "project"
            } else if frontmatter_is_area(frontmatter) {
                "area"
            } else if frontmatter_is_notebook(frontmatter) {
                "notebook"
            } else if frontmatter_is_record(frontmatter) {
                "record"
            } else {
                "note"
            };
            let parent = frontmatter_value(frontmatter, "parent")
                .and_then(wikilink_path_target);
            (
                kind,
                project_name_aliases(frontmatter).0,
                sase_project(frontmatter),
                parent,
            )
        }
        None => ("note", Vec::new(), None, None),
    };
    ChainNote {
        entry: ChainEntry {
            stem,
            path: slash_path(relative),
            kind,
            project_name_aliases: aliases,
            sase_project,
            agent_instructions: None,
        },
        parent,
        instructions: agent_instructions::read(contents),
    }
}

// -------------------------------------------------------------- snapshot

/// The task's title: the cleaned description with agent links, paren
/// fields, and every tag removed.
pub(crate) fn snapshot_title(description: &str, agent_prefix: &str) -> String {
    let without_links = strip_links_with_prefix(description, agent_prefix);
    let without_fields = PAREN_FIELD_RE.replace_all(&without_links, " ");
    let title = without_fields
        .split_whitespace()
        .filter(|token| !is_tag_token(token))
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        UNTITLED.to_string()
    } else {
        title
    }
}

/// An Obsidian tag token: `#` then tag characters, at least one of them
/// not a digit.
fn is_tag_token(token: &str) -> bool {
    let Some(rest) = token.strip_prefix('#') else {
        return false;
    };
    !rest.is_empty()
        && rest
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/'))
        && rest.chars().any(|ch| !ch.is_ascii_digit())
}

fn strip_links_with_prefix(text: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        let Some(close) = rest[open + 2..].find("]]") else {
            break;
        };
        let inner = &rest[open + 2..open + 2 + close];
        let embed = open > 0 && rest[..open].ends_with('!');
        if !embed && link_target(inner).starts_with(prefix) {
            out.push_str(&rest[..open]);
        } else {
            out.push_str(&rest[..open + 2 + close + 2]);
        }
        rest = &rest[open + 2 + close + 2..];
    }
    out.push_str(rest);
    out
}

fn snapshot_reqs(note: &NoteView<'_>, task: &NoteTask) -> Vec<SnapshotReq> {
    note.reqs
        .iter()
        .filter(|node| node.owner_line == task.line_index)
        .enumerate()
        .map(|(index, node)| SnapshotReq {
            n: index + 1,
            path: task_reqs::req_path(node),
            depth: node.depth,
            state: node.state.name(),
            text: node.semantic_text().to_string(),
            created_at: node.created_at_wire(),
        })
        .collect()
}

fn note_lead(body: &str) -> (Option<String>, Option<String>) {
    match classify_note_text(body) {
        Some(NoteLead::Canonical { signer }) => {
            (body.get(1..17).map(str::to_string), signer)
        }
        _ => (None, None),
    }
}

fn snapshot_notes(
    note: &NoteView<'_>,
    owned: &[&AnatomyRow],
) -> Vec<SnapshotNote> {
    owned
        .iter()
        .filter(|row| row.role == AnatomyRole::Note)
        .filter_map(|row| {
            let body = list_item_body(note.line(row.line_index))?.trim();
            let (stamp, signer) = note_lead(body);
            Some(SnapshotNote {
                stamp,
                signer,
                depth: row.depth,
                text: strip_note_stamp(body).trim().to_string(),
            })
        })
        .collect()
}

// ------------------------------------------------------------------ links

#[derive(Debug, Clone, PartialEq, Eq)]
struct LineLink {
    start: usize,
    end: usize,
    target: String,
    alias: Option<String>,
    embed: bool,
}

impl LineLink {
    /// Original destination including the fragment, without any display alias.
    fn destination<'a>(&self, line: &'a str) -> &'a str {
        line[self.start + 2..self.end - 2]
            .split('|')
            .next()
            .unwrap_or_default()
            .trim()
    }
}

/// Every `[[…]]` link on one line, code spans ignored.
fn line_links(line: &str) -> Vec<LineLink> {
    let masked = mask_code_spans(line);
    let mut links = Vec::new();
    let mut offset = 0;
    while let Some(open) = masked[offset..].find("[[").map(|at| offset + at) {
        let Some(close) = masked[open + 2..].find("]]").map(|at| open + 2 + at)
        else {
            break;
        };
        let inner = &line[open + 2..close];
        let alias = inner
            .split_once('|')
            .map(|(_, alias)| alias.trim().to_string())
            .filter(|alias| !alias.is_empty());
        links.push(LineLink {
            start: open,
            end: close + 2,
            target: link_target(inner).to_string(),
            alias,
            embed: open > 0 && line[..open].ends_with('!'),
        });
        offset = close + 2;
    }
    links
}

/// The note path of a wikilink's inner text: before any `|` alias and
/// `#` heading or block fragment.
fn link_target(inner: &str) -> &str {
    let before_alias = inner.split('|').next().unwrap_or(inner);
    before_alias
        .split('#')
        .next()
        .unwrap_or(before_alias)
        .trim()
}

/// `line` with every inline code span blanked (same byte length).
fn mask_code_spans(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
            out.push(ch);
        } else if in_code {
            out.extend(std::iter::repeat_n(' ', ch.len_utf8()));
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_image_path(target: &str) -> bool {
    Path::new(target)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        })
}

/// Image embeds on one line: `![[img.png|400]]` and local
/// `![alt](img.png)`. Keep the authored spelling for the guarded export path
/// checks, while preserving the old byte-free snapshot target projection.
fn image_embeds(line: &str) -> Vec<ImageTarget> {
    let mut targets: Vec<ImageTarget> = line_links(line)
        .into_iter()
        .filter(|link| link.embed && is_image_path(&link.target))
        .map(|link| ImageTarget {
            decoded_target: percent_decode(&link.target),
            raw_target: link.target.clone(),
            target: link.target,
        })
        .collect();
    let masked = mask_code_spans(line);
    for capture in MARKDOWN_IMAGE_RE.captures_iter(&masked) {
        let Some(range) = capture.get(1).map(|found| found.range()) else {
            continue;
        };
        let raw_target = line[range].to_owned();
        let target = percent_decode(&raw_target);
        if !target.contains("://") && is_image_path(&target) {
            targets.push(ImageTarget {
                target: target.clone(),
                raw_target,
                decoded_target: target,
            });
        }
    }
    targets
}

fn image_targets(line: &str) -> Vec<String> {
    image_embeds(line)
        .into_iter()
        .map(|embed| embed.target)
        .collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[index + 1..index + 3])
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            out.push(value);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// Lower-case basename → unique non-Markdown file path (`None` when
/// two files share the basename). Hidden and always-excluded folders are
/// skipped.
fn file_index(root: &Path) -> HashMap<String, Option<String>> {
    let mut index = HashMap::<String, Option<String>>::new();
    let paths = vault_cache::inventory(
        root,
        |name| {
            !name.to_string_lossy().starts_with('.')
                && !crate::native::is_always_excluded_note_directory_name(name)
        },
        |path| !vault_cache::markdown_file(path),
    )
    .unwrap_or_default();
    for path in paths {
        let relative = slash_path(&relative_of(root, &path));
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        index
            .entry(name.to_lowercase())
            .and_modify(|slot| {
                if slot.as_deref() != Some(relative.as_str()) {
                    *slot = None;
                }
            })
            .or_insert(Some(relative));
    }
    index
}
