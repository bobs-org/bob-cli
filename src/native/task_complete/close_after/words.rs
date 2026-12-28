//! Shared wording for the rule, previews and close notices.
use super::{Held, Plan, Reason, Row};

pub(crate) const BADGE: &str = "✓ completes later";

pub(crate) fn before_adding(
    source: &str,
    target: &str,
    replacement: Option<&str>,
    closed: bool,
) -> String {
    let effective = replacement.unwrap_or(target);
    if closed {
        format!("“{effective}” is already closed · “{source}” won't close by itself")
    } else if replacement.is_some() {
        format!("✓ Completes “{source}” when “{effective}” is done · it replaced “{target}”")
    } else {
        format!("✓ Completes “{source}” when “{target}” is done")
    }
}

impl Held {
    pub(super) fn new(task: Row, reason: Reason) -> Self {
        let title = &task.title;
        let why = match reason {
            Reason::Blocked => "it depends on another task",
            Reason::OpenRequirement => "it has an open requirement",
            Reason::OpenSubtask => "it has an open subtask",
            Reason::PlannedToday => "it is in today's plan",
            Reason::Repeats => "it repeats",
            Reason::Question => "it is a question",
            Reason::Email => "it is an email task",
            Reason::Event => "it is a calendar event",
            Reason::Project => "it is a project",
            Reason::Agent => "it has an agent",
            Reason::Canceled => "the other task was cancelled",
        };
        let message = if reason == Reason::Canceled {
            format!("“{title}” was waiting for this · still open")
        } else {
            format!("“{title}” stays open: {why}")
        };
        Self {
            task,
            reason,
            message,
        }
    }
}

impl Plan {
    /// Only promise the finishes the dry run actually planned. Held rows
    /// still belong in the final notice, never in the Accept button's cue.
    pub(crate) fn accept_message(&self) -> Option<String> {
        let first = &self.closed.first()?.task.title;
        let names = match self.closed.get(1) {
            None => format!("“{first}”"),
            Some(second) if self.closed.len() == 2 => {
                format!("“{first}” and “{}”", second.task.title)
            }
            Some(second) => format!(
                "“{first}”, “{}” and {} more",
                second.task.title,
                self.closed.len() - 2
            ),
        };
        Some(format!("Accepting also closes {names}"))
    }
}

pub(super) fn notice(target: Option<&str>, plan: &Plan) -> String {
    if plan.closed.is_empty() && plan.held.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    if let Some(target) = target {
        parts.push(format!("✓ {target}"));
    }
    let names: Vec<_> = plan
        .closed
        .iter()
        .take(2)
        .map(|row| format!("“{}”", row.task.title))
        .collect();
    if !names.is_empty() {
        parts.push(format!("also closed {}", names.join(" and ")));
    }
    parts.extend(
        plan.held
            .iter()
            .take(2 - names.len())
            .map(|row| row.message.clone()),
    );
    let more = (plan.closed.len() + plan.held.len()).saturating_sub(2);
    if more > 0 {
        parts.push(format!("and {more} more"));
    }
    parts.join(" · ")
}
