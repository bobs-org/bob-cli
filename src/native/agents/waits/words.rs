//! The words for a wait. The plugin shows the same ones, so the shared
//! vectors hold them too.

use super::{Reason, State, Wait};
use crate::native::agents::ownership::MachineOwnership;

/// Longest title on a chip, the `…` included.
const TITLE_MAX: usize = 28;

/// The chip of a task that waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chip {
    pub(crate) text: String,
    /// The task waits for something only Bryan can move.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) is_amber: bool,
}

/// What is still unfinished, most urgent first. Equals keep the order of
/// their links.
pub(crate) fn unfinished(waits: &[Wait]) -> Vec<&Wait> {
    let mut open: Vec<&Wait> = waits
        .iter()
        .filter(|wait| wait.state != State::Finished)
        .collect();
    open.sort_by_key(|wait| wait.state);
    open
}

/// `⧗ after “Fix the parser” +1 · needs you`, or `None` when nothing holds
/// the task.
pub(crate) fn chip(waits: &[Wait]) -> Option<Chip> {
    let open = unfinished(waits);
    let (first, others) = open.split_first()?;
    let mut text = format!("⧗ after “{}”", short_title(&first.title));
    if !others.is_empty() {
        text.push_str(&format!(" +{}", others.len()));
    }
    let word = first.state.word();
    if !word.is_empty() {
        text.push_str(&format!(" · {word}"));
    }
    Some(Chip {
        text,
        is_amber: matches!(first.state, State::Refused | State::NeedsYou),
    })
}

/// `Will run on apollo after “Fix the parser” lands`, or for `@auto`
/// `Bob will pick a machine after “Fix the parser” lands`. `None` when no
/// machine will run it.
pub(crate) fn launch_sentence(
    machine: &MachineOwnership,
    is_blocked: bool,
    waits: &[Wait],
) -> Option<String> {
    let mut text = if machine.auto {
        "Bob will pick a machine".to_owned()
    } else {
        let name = machine.name.as_deref().filter(|_| machine.known)?;
        format!("Will run on {name}")
    };
    if machine.source == "default" {
        text.push_str(" (default machine)");
    }
    let lands = unfinished(waits).split_first().map(|(first, others)| {
        match others.len() {
            0 => format!("“{}” lands", first.title),
            more => format!("“{}” and {more} more land", first.title),
        }
    });
    text.push_str(&match (is_blocked, lands) {
        (false, None) if machine.auto => {
            return Some("Bob is picking a machine".to_owned());
        }
        (false, None) => String::new(),
        (false, Some(lands)) => format!(" after {lands}"),
        (true, None) => " once unblocked".to_owned(),
        (true, Some(lands)) => format!(" once unblocked and {lands}"),
    });
    Some(text)
}

fn short_title(title: &str) -> String {
    if title.chars().count() <= TITLE_MAX {
        return title.to_owned();
    }
    let kept: String = title.chars().take(TITLE_MAX - 1).collect();
    format!("{}…", kept.trim_end())
}

impl State {
    /// What a chip adds after the title.
    fn word(self) -> &'static str {
        match self {
            Self::Refused => "can't start",
            Self::NeedsYou => "needs you",
            Self::NotStarted => "not started",
            Self::Waiting | Self::Finished => "",
        }
    }
}

impl Reason {
    /// The reason in plain words, about the task that is waited for.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::TaskDone => "It is checked off",
            Self::AgentDone => "Its work has landed",
            Self::AgentActive => "Its agent is still working",
            Self::AgentRequested => "Its agent has not started yet",
            Self::RedoPending => "Its redo has not started yet",
            Self::AgentUnreadable => "Its agent note can't be read yet",
            Self::NoAgent => "No agent works on it",
            Self::AgentDropped => "Its agent was dropped",
            Self::AgentLogged => "Its last run was logged",
            Self::AgentAsks => "Its agent has a question",
            Self::AgentFailed => "Its agent failed",
            Self::AgentPartial => "Its agent did only part of it",
            Self::AgentDeclined => "Its agent declined it",
            Self::AgentUnknown => "Its agent ended without a result",
            Self::RequestRefused => "Its own agent can't start",
            Self::TargetCanceled => "It was canceled",
            Self::TargetMissing => "It can't be found",
            Self::TargetAmbiguous => "Its link matches more than one task",
            Self::NotATask => "It isn't a task",
            Self::Loop => "It waits for this task too",
        }
    }

    /// What will start the waiting agent, or `None` when the wait is finished
    /// or the link has to be fixed first.
    pub(crate) fn starts(self) -> Option<&'static str> {
        match self {
            Self::AgentActive
            | Self::AgentRequested
            | Self::RedoPending
            | Self::AgentUnreadable
            | Self::AgentAsks
            | Self::RequestRefused => {
                Some("Starts when its agent is done, or when you check it off")
            }
            Self::NoAgent | Self::AgentDropped | Self::AgentLogged => Some(
                "Starts when you check it off, or when an agent finishes it",
            ),
            Self::AgentFailed
            | Self::AgentPartial
            | Self::AgentDeclined
            | Self::AgentUnknown => {
                Some("Check it off to start this agent anyway")
            }
            Self::TaskDone
            | Self::AgentDone
            | Self::TargetCanceled
            | Self::TargetMissing
            | Self::TargetAmbiguous
            | Self::NotATask
            | Self::Loop => None,
        }
    }
}
