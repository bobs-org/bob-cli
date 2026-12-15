//! Agent-note vocabulary and the v1 frontmatter facts.
//!
//! Every state, mode, origin, and outcome word is reserved here so later
//! epics extend behavior, not vocabulary. Facts carry already-inert strings:
//! agent-authored text is neutralized once, at the write boundary in
//! [`super::note`], and stored values are reused verbatim afterwards.

use serde::Serialize;

/// JSON contract version for `bob agents list`, `show`, and `update`.
pub(crate) const SCHEMA_VERSION: u32 = 1;

/// The `content:` marker every agent note carries: its prose is
/// agent-authored and was rendered inert by Bob.
pub(crate) const CONTENT_MARKER: &str = "agent-authored";

/// Frontmatter keys Bob owns, in canonical order. Unknown keys are kept.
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
];

/// Lifecycle state of one agent run.
///
/// All twelve words are reserved. This release writes only `running`,
/// `review`, `review_thin`, `declined`, `failed`, and `unknown`; the rest
/// belong to the dispatch loop (`claimed`, `queued`, `held`, `needs_you`)
/// and to Bryan's settling (`accepted`, `dropped`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

    /// States `bob agents update` may write in this release.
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

    /// Words `bob agents update --state` accepts, for help and errors.
    pub(crate) fn writable_words() -> Vec<&'static str> {
        Self::ALL
            .into_iter()
            .filter(|state| state.is_writable())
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

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str() == text.trim())
    }
}

/// Which writer created the note. `bob agents bind` is the first writer;
/// tests are the only constructor until it lands.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentOrigin {
    /// A launch gesture bound the agent to its task (`bob agents bind`).
    Bind,
    /// The dispatch loop claimed a tagged request (a later epic).
    Dispatch,
}

impl AgentOrigin {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Bind => "bind",
            Self::Dispatch => "dispatch",
        }
    }
}

/// The agent's own verdict from its return block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    pub(crate) launched_at: Option<String>,
    pub(crate) ended_at: Option<String>,
    pub(crate) outcome: Option<String>,
    pub(crate) summary: Option<String>,
    pub(crate) verify: Option<String>,
    pub(crate) evidence: u32,
}

/// One frontmatter value as Bob writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FactValue {
    Null,
    Text(String),
    Count(u32),
}

impl AgentFacts {
    /// The value Bob writes for `key`, or `None` for a key it does not own.
    pub(crate) fn value(&self, key: &str) -> Option<FactValue> {
        let text = |value: &Option<String>| {
            value
                .as_ref()
                .map_or(FactValue::Null, |text| FactValue::Text(text.clone()))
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
            "launched_at" => text(&self.launched_at),
            "ended_at" => text(&self.ended_at),
            "outcome" => text(&self.outcome),
            "summary" => text(&self.summary),
            "verify" => text(&self.verify),
            "evidence" => FactValue::Count(self.evidence),
            "content" => FactValue::Text(CONTENT_MARKER.to_owned()),
            _ => return None,
        })
    }
}
