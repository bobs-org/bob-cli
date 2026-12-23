//! The words Bob uses when a write would arm a task that still has TODOs.
//!
//! Every surface prints these strings unchanged: the CLI refusal and dry
//! run, the Obsidian card, and Mac Capture. `docs/task-todos.md` has the
//! table and `tests/fixtures/task_todos/card.json` pins it.

use super::clip;

/// Longest task title in a card subtitle, in characters, `…` included.
pub(crate) const MAX_TITLE_CHARS: usize = 60;

/// The gesture that would make a task a live agent request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // Capture only arms and carries.
pub(crate) enum ArmGesture {
    /// Tag a new or existing task.
    Arm,
    /// Reopen a closed task that is already tagged.
    Reopen,
    /// Split tagged text into its own task.
    Split,
    /// Carry a tagged requirement into its own task.
    Carry,
    /// Turn a tagged bullet into a task.
    Promote,
}

impl ArmGesture {
    /// Stable name for fixtures and callers.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Arm => "arm",
            Self::Reopen => "reopen",
            Self::Split => "split",
            Self::Carry => "carry",
            Self::Promote => "promote",
        }
    }
}

/// One task that the write arms and that has TODOs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CardTask<'a> {
    /// Vault-relative path of the note the task ends up in.
    pub(crate) path: &'a str,
    pub(crate) title: &'a str,
    pub(crate) count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CardCopy {
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) consequence: String,
    /// Label of the safe choice, which leaves the edit unapplied.
    #[cfg_attr(not(test), allow(dead_code))] // Only a card has buttons.
    pub(crate) keep: &'static str,
    /// Label of the affirmative choice.
    #[cfg_attr(not(test), allow(dead_code))] // Only a card has buttons.
    pub(crate) confirm: &'static str,
}

/// Build the card for a gesture that newly arms `armed_count` tasks, of
/// which `tasks` have TODOs. `None` when there is nothing to ask.
pub(crate) fn card_copy(
    gesture: ArmGesture,
    armed_count: usize,
    tasks: &[CardTask<'_>],
) -> Option<CardCopy> {
    let first = tasks.first()?;
    let total = tasks.iter().map(|task| task.count).sum::<usize>();
    let armed = armed_count.max(tasks.len());
    let todos = if total == 1 {
        "1 TODO".to_owned()
    } else {
        format!("{total} TODOs")
    };
    let what = match (gesture, armed) {
        (ArmGesture::Arm, 1) => "Arm #agent".to_owned(),
        (ArmGesture::Arm, _) => format!("Arm #agent on {armed} tasks"),
        (ArmGesture::Reopen, 1) => "Reopen #agent task".to_owned(),
        (ArmGesture::Reopen, _) => format!("Reopen {armed} #agent tasks"),
        (ArmGesture::Split, 1) => "Split into an #agent task".to_owned(),
        (ArmGesture::Split, _) => format!("Split into {armed} #agent tasks"),
        (ArmGesture::Carry, 1) => "Carry into an #agent task".to_owned(),
        (ArmGesture::Carry, _) => format!("Carry into {armed} #agent tasks"),
        (ArmGesture::Promote, 1) => "Promote to an #agent task".to_owned(),
        (ArmGesture::Promote, _) => {
            format!("Promote to {armed} #agent tasks")
        }
    };
    let subtitle = if armed == 1 {
        format!("{} · {}", first.path, clip(first.title, MAX_TITLE_CHARS))
    } else {
        match tasks.len() {
            2 if armed == 2 => "Both tasks have TODOs".to_owned(),
            all if all == armed => format!("All {armed} tasks have TODOs"),
            1 if total == 1 => format!("1 of {armed} tasks has a TODO"),
            1 => format!("1 of {armed} tasks has TODOs"),
            some => format!("{some} of {armed} tasks have TODOs"),
        }
    };
    let kept = format!(
        "keeps the {} in the {}.",
        if total == 1 { "TODO" } else { "TODOs" },
        if tasks.len() == 1 { "task" } else { "tasks" },
    );
    let live = if armed == 1 {
        "makes a live agent request"
    } else {
        "makes live agent requests"
    };
    let (consequence, keep, confirm) = match gesture {
        ArmGesture::Arm => {
            (format!("Arming {kept}"), "Keep untagged", "Arm anyway")
        }
        ArmGesture::Reopen => (
            format!("Reopening {live} and {kept}"),
            "Keep closed",
            "Reopen anyway",
        ),
        ArmGesture::Split => (
            format!("Splitting {live} and {kept}"),
            "Don't split",
            "Split anyway",
        ),
        ArmGesture::Carry => (
            format!("Carrying {live} and {kept}"),
            "Don't carry",
            "Carry anyway",
        ),
        ArmGesture::Promote => (
            format!("Promoting {live} and {kept}"),
            "Don't promote",
            "Promote anyway",
        ),
    };
    Some(CardCopy {
        title: format!("{what} with {todos}?"),
        subtitle,
        consequence,
        keep,
        confirm,
    })
}
