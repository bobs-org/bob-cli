//! Agent-note vocabulary and the v1 frontmatter facts.
//!
//! Every state, mode, origin, and outcome word is reserved here so later
//! epics extend behavior, not vocabulary. Facts carry already-inert strings:
//! agent-authored text is neutralized once, at the write boundary in
//! [`super::note`], and stored values are reused verbatim afterwards.

use serde::{Deserialize, Serialize};

/// JSON contract version for `bob agents list`, `show`, and `update`.
pub(crate) const SCHEMA_VERSION: u32 = 1;

/// The `content:` marker every agent note carries: its prose is
/// agent-authored and was rendered inert by Bob.
pub(crate) const CONTENT_MARKER: &str = "agent-authored";

/// Frontmatter keys Bob owns, in canonical order. Unknown keys are kept.
///
/// The [`DISPATCH_KEYS`] after `content` were added to v1 additively and
/// are sparse: Bob writes one only once it holds a value, so a note no
/// dispatch write touched stays byte-identical to an epic 1 note.
pub(crate) const FRONTMATTER_KEYS: &[&str] = &[
    "parent",
    "agent",
    "run",
    "task",
    "project",
    "mode",
    "origin",
    "state",
    "state_since",
    "model",
    "host",
    "launched_at",
    "ended_at",
    "outcome",
    "summary",
    "verify",
    "evidence",
    "content",
    "request",
    "dispatch_host",
    "bead",
    "reason",
    "observed_at",
    "host_outcome",
    "host_commits",
    "host_artifacts",
    "size",
    "visibility",
    "next",
    "change_request",
    "progress",
    "report_artifact",
    "gate_id",
    "task_changes_sent",
    "task_changes_at",
    "task_changes_read_at",
    "task_changes_state",
    "task_changes_missed",
    "task_changes_reason",
    "task_block_changed",
    "for_bead",
    "for_bead_state",
    "recipe",
    "logged_at",
    "logged_state",
    "log_settled_at",
    "agent_count",
];

/// The sparse dispatch keys: written only once they hold a value, and
/// never appended to a note while empty.
pub(crate) const DISPATCH_KEYS: &[&str] = &[
    "request",
    "dispatch_host",
    "bead",
    "reason",
    "observed_at",
    "host_outcome",
    "host_commits",
    "host_artifacts",
    "size",
    "visibility",
    "next",
    "change_request",
    "progress",
    "report_artifact",
    "gate_id",
    "task_changes_sent",
    "task_changes_at",
    "task_changes_read_at",
    "task_changes_state",
    "task_changes_missed",
    "task_changes_reason",
    "task_block_changed",
    "for_bead",
    "for_bead_state",
    "recipe",
    "logged_at",
    "logged_state",
    "log_settled_at",
    "agent_count",
];

/// Longest sparse `gate_id` or `for_bead`, in characters.
pub(crate) const ID_MAX_CHARS: usize = 128;

/// Why a non-empty `gate_id` was refused.
pub(crate) const GATE_ID_INVALID: &str =
    "--gate-id must be 1–128 characters of A–Z, a–z, 0–9, '.', '_', ':', or '-'";

/// Why a non-empty `gate_id` was refused on a non-`needs_you` note.
pub(crate) const GATE_ID_NEEDS_YOU: &str =
    "--gate-id is only valid when the note's state is needs_you";

/// Why a non-empty `for_bead` was refused.
pub(crate) const FOR_BEAD_INVALID: &str =
    "--for-bead must be 1–128 characters of A–Z, a–z, 0–9, '.', '_', ':', or '-'";

/// Why a `for_bead_state` was refused on a note without a `for_bead`.
pub(crate) const FOR_BEAD_STATE_BEAD: &str =
    "--for-bead-state is only valid when the note has a for_bead";

/// Why `--log-settled` was refused on a note that nobody logged.
pub(crate) const LOG_SETTLED_LOGGED: &str =
    "--log-settled is only valid when the note has a logged_at";

/// Why `--resume` was refused without `--origin dispatch`.
pub(crate) const RESUME_DISPATCH_ONLY: &str =
    "--resume requires --origin dispatch";

/// Why an empty `--resume` value was refused.
pub(crate) const RESUME_EMPTY: &str = "--resume must not be empty";

/// Why `--resume` was refused without an active `--state`.
pub(crate) const RESUME_ACTIVE_STATE: &str =
    "--resume requires an active --state (claimed, queued, held, running, or needs_you)";

/// Why `--resume` was refused without `--request`.
pub(crate) const RESUME_REQUEST_REQUIRED: &str =
    "--resume requires --request naming the note's request";

/// Why `--resume` was refused alongside `--next`.
pub(crate) const RESUME_CONFLICTS_NEXT: &str =
    "--resume cannot be combined with --next";

/// Why `--resume` was refused alongside `--log-settled`.
pub(crate) const RESUME_CONFLICTS_LOG_SETTLED: &str =
    "--resume cannot be combined with --log-settled";

/// Parse a `--gate-id` value: empty after trim clears (`None`).
pub(crate) fn parse_gate_id(raw: &str) -> Result<Option<String>, &'static str> {
    parse_id(raw, GATE_ID_INVALID)
}

/// Parse a `--for-bead` value: empty after trim clears (`None`).
pub(crate) fn parse_for_bead(
    raw: &str,
) -> Result<Option<String>, &'static str> {
    parse_id(raw, FOR_BEAD_INVALID)
}

/// An opaque ID is 1..=128 characters of `[A-Za-z0-9._:-]`; anything else
/// that is not empty is refused as `invalid`.
fn parse_id(
    raw: &str,
    invalid: &'static str,
) -> Result<Option<String>, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let ok = trimmed.chars().count() <= ID_MAX_CHARS
        && trimmed.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ':' | '-')
        });
    if ok {
        Ok(Some(trimmed.to_owned()))
    } else {
        Err(invalid)
    }
}

/// Lifecycle state of one agent run.
///
/// All twelve words are reserved. Every writer may write `running`,
/// `review`, `review_thin`, `declined`, `failed`, and `unknown`. The
/// dispatch loop (`--origin dispatch`, checked against the request owner)
/// may also write `claimed`, `queued`, `held`, `needs_you`, and `dropped`.
/// `accepted` is written only by `bob agents accept`, never by `update`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AgentState {
    Claimed,
    Queued,
    Held,
    Running,
    NeedsYou,
    Review,
    ReviewThin,
    Declined,
    Failed,
    Unknown,
    Accepted,
    Dropped,
}

impl AgentState {
    pub(crate) const ALL: [Self; 12] = [
        Self::Claimed,
        Self::Queued,
        Self::Held,
        Self::Running,
        Self::NeedsYou,
        Self::Review,
        Self::ReviewThin,
        Self::Declined,
        Self::Failed,
        Self::Unknown,
        Self::Accepted,
        Self::Dropped,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Claimed => "claimed",
            Self::Queued => "queued",
            Self::Held => "held",
            Self::Running => "running",
            Self::NeedsYou => "needs_you",
            Self::Review => "review",
            Self::ReviewThin => "review_thin",
            Self::Declined => "declined",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            Self::Accepted => "accepted",
            Self::Dropped => "dropped",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == text.trim())
    }

    /// The agent has returned or stopped. Within one run a terminal state
    /// never moves back to an active one.
    pub(crate) fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Review
                | Self::ReviewThin
                | Self::Declined
                | Self::Failed
                | Self::Unknown
                | Self::Accepted
                | Self::Dropped
        )
    }

    /// The states `bob agents redo` accepts: the run came back, and nobody
    /// has settled it.
    pub(crate) fn takes_redo(self) -> bool {
        matches!(
            self,
            Self::Review | Self::ReviewThin | Self::Failed | Self::Declined
        )
    }

    /// States any `bob agents update` may write.
    pub(crate) fn is_writable(self) -> bool {
        matches!(
            self,
            Self::Running
                | Self::Review
                | Self::ReviewThin
                | Self::Declined
                | Self::Failed
                | Self::Unknown
        )
    }

    /// States a dispatch-origin `bob agents update` may write: every
    /// writable state plus the dispatch loop's reserved states.
    pub(crate) fn is_dispatch_writable(self) -> bool {
        self.is_writable()
            || matches!(
                self,
                Self::Claimed
                    | Self::Queued
                    | Self::Held
                    | Self::NeedsYou
                    | Self::Dropped
            )
    }

    /// Words `bob agents update --state` accepts, for help and errors.
    pub(crate) fn writable_words() -> Vec<&'static str> {
        Self::ALL
            .into_iter()
            .filter(|state| state.is_writable())
            .map(Self::as_str)
            .collect()
    }

    /// Words only a dispatch-origin update may write.
    pub(crate) fn dispatch_only_words() -> Vec<&'static str> {
        Self::ALL
            .into_iter()
            .filter(|state| {
                state.is_dispatch_writable() && !state.is_writable()
            })
            .map(Self::as_str)
            .collect()
    }
}

/// How the run was launched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentMode {
    Direct,
    Plan,
    Research,
    Manual,
}

impl AgentMode {
    pub(crate) const ALL: [Self; 4] =
        [Self::Direct, Self::Plan, Self::Research, Self::Manual];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Plan => "plan",
            Self::Research => "research",
            Self::Manual => "manual",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str() == text.trim())
    }
}

/// Which writer created the note. `bob agents bind` is the first writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AgentOrigin {
    /// A launch gesture bound the agent to its task (`bob agents bind`).
    Bind,
    /// The dispatch loop claimed a tagged request
    /// (`bob agents bind --state claimed --origin dispatch`).
    Dispatch,
}

impl AgentOrigin {
    pub(crate) const ALL: [Self; 2] = [Self::Bind, Self::Dispatch];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Bind => "bind",
            Self::Dispatch => "dispatch",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|origin| origin.as_str() == text.trim())
    }
}

/// What the host's own records say about a finished run, as opposed to the
/// agent's claimed `outcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostOutcome {
    Completed,
    Failed,
    Unknown,
}

impl HostOutcome {
    pub(crate) const ALL: [Self; 3] =
        [Self::Completed, Self::Failed, Self::Unknown];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == text.trim())
    }
}

/// The agent's own verdict from its return block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AgentOutcome {
    Done,
    Partial,
    Declined,
}

impl AgentOutcome {
    pub(crate) const ALL: [Self; 3] =
        [Self::Done, Self::Partial, Self::Declined];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Partial => "partial",
            Self::Declined => "declined",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == text.trim())
    }
}

/// Effort size written on a dispatch note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentSize {
    Xsmall,
    Small,
    Medium,
    Large,
    Xlarge,
}

impl AgentSize {
    pub(crate) const ALL: [Self; 5] = [
        Self::Xsmall,
        Self::Small,
        Self::Medium,
        Self::Large,
        Self::Xlarge,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Xsmall => "xsmall",
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Xlarge => "xlarge",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|size| size.as_str() == text.trim())
    }
}

/// Who may see a dispatch note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentVisibility {
    Private,
    Public,
}

impl AgentVisibility {
    pub(crate) const ALL: [Self; 2] = [Self::Private, Self::Public];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|visibility| visibility.as_str() == text.trim())
    }
}

/// How far Bryan's changes to the task got while its agent worked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskChangesState {
    /// On the bead, and the agent has not read all of them.
    Sent,
    /// The agent has read every one.
    Read,
    /// The last one could not go to the bead.
    Blocked,
    /// The run returned before all of them were sent and read.
    Missed,
}

impl TaskChangesState {
    pub(crate) const ALL: [Self; 4] =
        [Self::Blocked, Self::Missed, Self::Read, Self::Sent];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Read => "read",
            Self::Blocked => "blocked",
            Self::Missed => "missed",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == text.trim())
    }

    /// Whether a change can be kept from the agent in this state, so that a
    /// reason says something.
    pub(crate) fn has_reason(self) -> bool {
        matches!(self, Self::Blocked | Self::Missed)
    }
}

/// Why a change could not go to the bead. A code and never text, because the
/// reason stands in a note that a public bead may be about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskChangesReason {
    AttachmentNotFound,
    AttachmentTooLarge,
    AttachmentUnsupported,
    DestinationChanged,
    NeedsUpdate,
    Other,
    PrivateLink,
    PrivateNote,
    StoreUnavailable,
    StoreUnknown,
    TaskUnavailable,
}

impl TaskChangesReason {
    pub(crate) const ALL: [Self; 11] = [
        Self::AttachmentNotFound,
        Self::AttachmentTooLarge,
        Self::AttachmentUnsupported,
        Self::DestinationChanged,
        Self::NeedsUpdate,
        Self::Other,
        Self::PrivateLink,
        Self::PrivateNote,
        Self::StoreUnavailable,
        Self::StoreUnknown,
        Self::TaskUnavailable,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::AttachmentNotFound => "attachment_not_found",
            Self::AttachmentTooLarge => "attachment_too_large",
            Self::AttachmentUnsupported => "attachment_unsupported",
            Self::DestinationChanged => "destination_changed",
            Self::NeedsUpdate => "needs_update",
            Self::Other => "other",
            Self::PrivateLink => "private_link",
            Self::PrivateNote => "private_note",
            Self::StoreUnavailable => "store_unavailable",
            Self::StoreUnknown => "store_unknown",
            Self::TaskUnavailable => "task_unavailable",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|reason| reason.as_str() == text.trim())
    }
}

/// Why a `task_changes_reason` was refused.
pub(crate) const TASK_CHANGES_REASON_STATE: &str =
    "--task-changes-reason is only valid when task_changes_state is blocked or missed";

/// What became of the bead named by `for_bead`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForBeadState {
    /// The run is still open.
    Working,
    /// This run delivered the bead.
    Closed,
    /// The bead closed without this run.
    ClosedElsewhere,
    /// The run ended, and the bead is still open.
    Open,
}

impl ForBeadState {
    pub(crate) const ALL: [Self; 4] = [
        Self::Closed,
        Self::ClosedElsewhere,
        Self::Open,
        Self::Working,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Closed => "closed",
            Self::ClosedElsewhere => "closed_elsewhere",
            Self::Open => "open",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == text.trim())
    }
}

/// The v1 frontmatter facts of one agent note.
///
/// Strings are stored exactly as written: Bob-built links (`parent`,
/// `task`) and already-inert text. `mode`, `origin`, and `outcome` keep the
/// stored word so an unknown future word still reads back faithfully.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AgentFacts {
    pub(crate) parent: Option<String>,
    pub(crate) agent: String,
    pub(crate) run: String,
    pub(crate) task: Option<String>,
    pub(crate) project: Option<String>,
    pub(crate) mode: Option<String>,
    pub(crate) origin: Option<String>,
    pub(crate) state: AgentState,
    pub(crate) state_since: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) host: Option<String>,
    /// Machine that created a dispatch claim. Missing on older and manual notes.
    pub(crate) dispatch_host: Option<String>,
    pub(crate) launched_at: Option<String>,
    pub(crate) ended_at: Option<String>,
    pub(crate) outcome: Option<String>,
    pub(crate) summary: Option<String>,
    pub(crate) verify: Option<String>,
    pub(crate) evidence: u32,
    /// The dispatch request ID; the generation key of a dispatch note.
    pub(crate) request: Option<String>,
    /// The bead the dispatch request was drafted as.
    pub(crate) bead: Option<String>,
    /// Why the run is held, failed, or declined (at most 60 characters).
    pub(crate) reason: Option<String>,
    /// RFC 3339 instant the host last saw the run alive.
    pub(crate) observed_at: Option<String>,
    /// Host-attested: what the host's records say the run did.
    pub(crate) host_outcome: Option<String>,
    /// Host-attested: commits the host saw the run make.
    pub(crate) host_commits: Option<u32>,
    /// Host-attested: artifacts the host saw the run produce.
    pub(crate) host_artifacts: Option<u32>,
    /// Effort size (`xsmall`…`xlarge`).
    pub(crate) size: Option<String>,
    /// `private` or `public`.
    pub(crate) visibility: Option<String>,
    /// Stem of the generation that superseded this note.
    pub(crate) next: Option<String>,
    /// UUID of the pending change request written by `bob agents redo`.
    pub(crate) change_request: Option<String>,
    /// Inert one-line dispatch progress (e.g. `Epic · 2/5`).
    pub(crate) progress: Option<String>,
    /// Inert one-line host-attested artifact (e.g. `file:explicit:<id>`).
    pub(crate) report_artifact: Option<String>,
    /// Opaque SASE pending-gate notification ID; sparse, `needs_you` only.
    pub(crate) gate_id: Option<String>,
    /// How many changes to the task went to the bead during this run.
    pub(crate) task_changes_sent: Option<u32>,
    /// RFC 3339 instant the last of them went there.
    pub(crate) task_changes_at: Option<String>,
    /// RFC 3339 instant the agent had read all of them.
    pub(crate) task_changes_read_at: Option<String>,
    /// How far they got: `sent`, `read`, `blocked`, or `missed`.
    pub(crate) task_changes_state: Option<String>,
    /// How many the run returned without.
    pub(crate) task_changes_missed: Option<u32>,
    /// Why one could not go to the bead: a [`TaskChangesReason`] code.
    pub(crate) task_changes_reason: Option<String>,
    /// The task's `sase` block is not the one the run started with.
    pub(crate) task_block_changed: Option<bool>,
    /// The bead this run works on, besides the one it was drafted as.
    pub(crate) for_bead: Option<String>,
    /// What became of it (`working`, `closed`, `closed_elsewhere`, or `open`).
    pub(crate) for_bead_state: Option<String>,
    /// `sha256:` revision of the `sase` block the claim saved in the managed
    /// region.
    pub(crate) recipe: Option<String>,
    /// RFC 3339 instant the run was filed in its task's Agent Log. It asks
    /// the run's owner to finish the run.
    pub(crate) logged_at: Option<String>,
    /// The state the run had then.
    pub(crate) logged_state: Option<String>,
    /// RFC 3339 instant the owner confirmed that nothing of it is left.
    pub(crate) log_settled_at: Option<String>,
    /// How many agents worked on the task, this one included.
    pub(crate) agent_count: Option<u32>,
}

/// One frontmatter value as Bob writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FactValue {
    Null,
    Text(String),
    Count(u32),
    Flag(bool),
}

impl AgentFacts {
    /// The value Bob writes for `key`, or `None` for a key it does not own.
    pub(crate) fn value(&self, key: &str) -> Option<FactValue> {
        let text = |value: &Option<String>| {
            value
                .as_ref()
                .map_or(FactValue::Null, |text| FactValue::Text(text.clone()))
        };
        let count = |value: Option<u32>| {
            value.map_or(FactValue::Null, FactValue::Count)
        };
        Some(match key {
            "parent" => text(&self.parent),
            "agent" => FactValue::Text(self.agent.clone()),
            "run" => FactValue::Text(self.run.clone()),
            "task" => text(&self.task),
            "project" => text(&self.project),
            "mode" => text(&self.mode),
            "origin" => text(&self.origin),
            "state" => FactValue::Text(self.state.as_str().to_owned()),
            "state_since" => text(&self.state_since),
            "model" => text(&self.model),
            "host" => text(&self.host),
            "dispatch_host" => text(&self.dispatch_host),
            "launched_at" => text(&self.launched_at),
            "ended_at" => text(&self.ended_at),
            "outcome" => text(&self.outcome),
            "summary" => text(&self.summary),
            "verify" => text(&self.verify),
            "evidence" => FactValue::Count(self.evidence),
            "content" => FactValue::Text(CONTENT_MARKER.to_owned()),
            "request" => text(&self.request),
            "bead" => text(&self.bead),
            "reason" => text(&self.reason),
            "observed_at" => text(&self.observed_at),
            "host_outcome" => text(&self.host_outcome),
            "host_commits" => count(self.host_commits),
            "host_artifacts" => count(self.host_artifacts),
            "size" => text(&self.size),
            "visibility" => text(&self.visibility),
            "next" => text(&self.next),
            "change_request" => text(&self.change_request),
            "progress" => text(&self.progress),
            "report_artifact" => text(&self.report_artifact),
            "gate_id" => text(&self.gate_id),
            "task_changes_sent" => count(self.task_changes_sent),
            "task_changes_at" => text(&self.task_changes_at),
            "task_changes_read_at" => text(&self.task_changes_read_at),
            "task_changes_state" => text(&self.task_changes_state),
            "task_changes_missed" => count(self.task_changes_missed),
            "task_changes_reason" => text(&self.task_changes_reason),
            "task_block_changed" => self
                .task_block_changed
                .map_or(FactValue::Null, FactValue::Flag),
            "for_bead" => text(&self.for_bead),
            "for_bead_state" => text(&self.for_bead_state),
            "recipe" => text(&self.recipe),
            "logged_at" => text(&self.logged_at),
            "logged_state" => text(&self.logged_state),
            "log_settled_at" => text(&self.log_settled_at),
            "agent_count" => count(self.agent_count),
            _ => return None,
        })
    }
}
