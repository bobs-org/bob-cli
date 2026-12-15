//! The built-in task tags a capture directive can write.
//!
//! Five tags are reserved and always parse: the clock pair (`#off`, `#on`)
//! and the agent request family (`#agent`, `#agent_plan`,
//! `#agent_research`). Each carries a conflict group: a task holds at most
//! one clock tag and at most one agent mode. The vault readers stay in
//! `clock_tags` and `agent_tags`; this table names their spellings instead
//! of repeating them.
//!
//! Grammar 49 reaches two built-ins through one-letter capture directives
//! (`%o` writes `#off`, `%a` writes `#agent`); the capture language owns
//! those spellings, and `task_tag_policy` owns their refusals.

use crate::native::agent_tags::{
    AGENT_PLAN_TAG, AGENT_RESEARCH_TAG, AGENT_TAG,
};
use crate::native::clock_tags::{OFF_TAG, ON_TAG};
use crate::native::pomodoro_homes::Hue;

/// The built-in `%o` writes.
pub(crate) const OFF: &str = "off";

/// The built-in `%a` writes.
pub(crate) const AGENT: &str = "agent";

/// A conflict group. The order is grammar 49's fixed handling order: clock
/// tags are checked and written before agent tags, whatever order the
/// directives were typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum TaskTagGroup {
    /// `#off` / `#on`: at most one per task.
    Clock,
    /// `#agent`, `#agent_plan`, `#agent_research`: at most one agent mode.
    Agent,
}

impl TaskTagGroup {
    /// Stable machine name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::Agent => "agent",
        }
    }
}

/// One reserved built-in task tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BuiltinTaskTag {
    /// Canonical name, without `#`.
    pub(crate) name: &'static str,
    /// Canonical Obsidian spelling, `#` included.
    pub(crate) tag: &'static str,
    pub(crate) group: TaskTagGroup,
    /// Draft hue for the tag; `None` paints the muted tag ink. Grammar 50's
    /// `task_tag` spans read it; tests are its only reader until then.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) hue: Option<Hue>,
    /// One-line menu description. Grammar 50's tag menu reads it; tests are
    /// its only reader until then.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) description: &'static str,
}

/// The five reserved built-ins, in default menu order.
pub(crate) const BUILTIN_TASK_TAGS: [BuiltinTaskTag; 5] = [
    BuiltinTaskTag {
        name: AGENT,
        tag: AGENT_TAG,
        group: TaskTagGroup::Agent,
        hue: Some(Hue::Violet),
        description: "Ask Bob to hand this task to a SASE agent",
    },
    BuiltinTaskTag {
        name: "agent_plan",
        tag: AGENT_PLAN_TAG,
        group: TaskTagGroup::Agent,
        hue: Some(Hue::Violet),
        description: "Ask Bob to hand this task to a SASE planning agent",
    },
    BuiltinTaskTag {
        name: "agent_research",
        tag: AGENT_RESEARCH_TAG,
        group: TaskTagGroup::Agent,
        hue: Some(Hue::Violet),
        description: "Ask Bob to hand this task to a SASE research agent",
    },
    BuiltinTaskTag {
        name: OFF,
        tag: OFF_TAG,
        group: TaskTagGroup::Clock,
        hue: None,
        description: "Keep Pomodoros linked only to this task off the work clock",
    },
    BuiltinTaskTag {
        name: "on",
        tag: ON_TAG,
        group: TaskTagGroup::Clock,
        hue: Some(Hue::Green),
        description:
            "Keep this task on the work clock where its note or type defaults off",
    },
];

/// The built-in named exactly `name` (no `#`), if any.
pub(crate) fn builtin(name: &str) -> Option<&'static BuiltinTaskTag> {
    BUILTIN_TASK_TAGS.iter().find(|entry| entry.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{agent_tags, clock_tags, reserved_tags};

    #[test]
    fn names_match_the_vault_readers_spellings() {
        for entry in &BUILTIN_TASK_TAGS {
            assert_eq!(entry.tag, format!("#{}", entry.name));
            assert!(reserved_tags::is_reserved_type_name(entry.name));
            assert!(!entry.description.is_empty());
            assert_eq!(builtin(entry.name), Some(entry));
        }
        let agent_family = BUILTIN_TASK_TAGS
            .iter()
            .filter(|entry| entry.group == TaskTagGroup::Agent)
            .map(|entry| entry.tag)
            .collect::<Vec<_>>();
        assert_eq!(
            agent_family,
            agent_tags::AGENT_REQUEST_TAGS
                .iter()
                .map(|entry| entry.tag)
                .collect::<Vec<_>>()
        );
        let clock = BUILTIN_TASK_TAGS
            .iter()
            .filter(|entry| entry.group == TaskTagGroup::Clock)
            .map(|entry| entry.tag)
            .collect::<Vec<_>>();
        assert_eq!(clock, [clock_tags::OFF_TAG, clock_tags::ON_TAG]);
        assert_eq!(builtin("Agent"), None);
        assert_eq!(builtin("#agent"), None);
    }

    #[test]
    fn hues_follow_the_palette_mutes() {
        assert_eq!(builtin(OFF).and_then(|entry| entry.hue), None);
        assert_eq!(builtin("on").and_then(|entry| entry.hue), Some(Hue::Green));
        for name in [AGENT, "agent_plan", "agent_research"] {
            assert_eq!(
                builtin(name).and_then(|entry| entry.hue),
                Some(Hue::Violet)
            );
        }
        assert!(TaskTagGroup::Clock < TaskTagGroup::Agent);
        assert_eq!(TaskTagGroup::Clock.as_str(), "clock");
        assert_eq!(TaskTagGroup::Agent.as_str(), "agent");
    }
}
