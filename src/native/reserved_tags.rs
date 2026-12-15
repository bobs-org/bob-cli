//! Capture-edge tags Bob reserves as task tags, never task types: the clock
//! tags (`clock_tags`) and the agent request family (`agent_tags`).
//!
//! Type configuration, type rename/split, and capture's type-marker lexer
//! ask this module, so every surface shares one reserved vocabulary and
//! names the family a rejected name belongs to.

use crate::native::{agent_tags, clock_tags};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReservedTagFamily {
    Clock,
    AgentRequest,
}

impl ReservedTagFamily {
    /// Short family name for one-line warnings.
    pub(crate) fn short_label(self) -> &'static str {
        match self {
            Self::Clock => "clock tags",
            Self::AgentRequest => "agent request tags",
        }
    }

    /// Family name plus every reserved spelling.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Clock => {
                "clock tags (#off, #on, #offclock, #off-clock, #untracked)"
            }
            Self::AgentRequest => {
                "agent request tags (#agent, #agent_plan, #agent_research)"
            }
        }
    }

    /// Recovery hint for a rejected type name.
    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Clock => {
                "choose a task type name outside the clock-tag spellings"
            }
            Self::AgentRequest => {
                "choose a task type name outside the agent request tags"
            }
        }
    }
}

/// The reserved family a type name belongs to, if any.
pub(crate) fn reserved_type_family(name: &str) -> Option<ReservedTagFamily> {
    if clock_tags::is_reserved_type_name(name) {
        Some(ReservedTagFamily::Clock)
    } else if agent_tags::is_reserved_type_name(name) {
        Some(ReservedTagFamily::AgentRequest)
    } else {
        None
    }
}

/// Whether a type name is reserved by either family.
pub(crate) fn is_reserved_type_name(name: &str) -> bool {
    reserved_type_family(name).is_some()
}

/// Match a reserved tag of either family at `start` (the `#`), returning the
/// tag's end and its family.
pub(crate) fn capture_edge_tag(
    text: &str,
    start: usize,
) -> Option<(usize, ReservedTagFamily)> {
    clock_tags::capture_edge_tag_end(text, start)
        .map(|end| (end, ReservedTagFamily::Clock))
        .or_else(|| {
            agent_tags::capture_edge_tag_end(text, start)
                .map(|end| (end, ReservedTagFamily::AgentRequest))
        })
}
