//! Human-only actor guard for `bob agents accept|drop|redo`.
//!
//! These verbs settle Bryan's review of agent work. An agent signature —
//! a configured `agent.name_env` variable that names the runner, or one
//! whose value the NAME grammar rejects — is refused so a hijacked or
//! confused agent cannot accept, drop, or redo its own work.

use crate::native::agent_signature::{
    agent_present, resolve_agent_for_records,
};

use super::{
    model::{AgentFacts, AgentState},
    note::SettleError,
    store::{AgentsError, Located},
};

/// The teaching copy every human-only verb prints on `agent_refused`.
pub(crate) const AGENT_REFUSED_MESSAGE: &str =
    "agents cannot settle, drop or redo agent work · ask Bryan";

/// Refuse when an agent is running this command.
pub(crate) fn refuse_agent_actor() -> Result<(), AgentsError> {
    refuse_agent_actor_saying(AGENT_REFUSED_MESSAGE)
}

/// [`refuse_agent_actor`] for a command that is not about settling work.
pub(crate) fn refuse_agent_actor_saying(
    message: &str,
) -> Result<(), AgentsError> {
    let (signature, warnings) = resolve_agent_for_records();
    if agent_present(signature.as_ref(), &warnings) {
        Err(AgentsError::refused("agent_refused", message.to_owned()))
    } else {
        Ok(())
    }
}

/// `--expect-state` against the live note. An already-settled note
/// (accept already `accepted`, drop already `dropped`) ignores the guard
/// so a card double-press stays idempotent.
pub(crate) fn check_expect_state(
    current: AgentState,
    expect: Option<AgentState>,
    already_done: bool,
    path: &str,
) -> Result<(), AgentsError> {
    if already_done {
        return Ok(());
    }
    let Some(expect) = expect else {
        return Ok(());
    };
    if current == expect {
        return Ok(());
    }
    Err(AgentsError::refused(
        "state_conflict",
        format!(
            "{path} is `{}`; expected `{}`",
            current.as_str(),
            expect.as_str()
        ),
    ))
}

/// Refuse to accept or redo a run that is filed in its task's Agent Log: its
/// owner is ending it, or has.
pub(crate) fn refuse_logged(
    command: &str,
    located: &Located,
    facts: &AgentFacts,
) -> Result<(), AgentsError> {
    let Some(logged_at) = &facts.logged_at else {
        return Ok(());
    };
    Err(AgentsError::refused(
        "run_logged",
        format!(
            "{} was filed in its task's Agent Log at {logged_at}, so {command} \
             no longer applies; start a new run on the task instead",
            located.relative
        ),
    ))
}

/// Map a document-level settle error onto the CLI error envelope.
pub(crate) fn settle_error(
    command: &str,
    located: &Located,
    error: SettleError,
) -> AgentsError {
    match error {
        SettleError::Damaged(damage) => AgentsError::refused(
            "agent_note_damaged",
            format!("{} is damaged: {}", located.relative, damage.reason),
        ),
        SettleError::StateConflict { from, allowed } => AgentsError::refused(
            "state_conflict",
            format!(
                "{} is `{}`; {command} is allowed from {allowed}",
                located.relative,
                from.as_str()
            ),
        ),
        SettleError::EmptyFeedback => AgentsError::refused(
            "invalid_value",
            "--feedback-file must not be empty".to_owned(),
        ),
        SettleError::FeedbackTooLong(chars) => AgentsError::refused(
            "invalid_value",
            format!(
                "--feedback-file is {chars} characters; keep it to {}",
                super::note::FEEDBACK_MAX_CHARS
            ),
        ),
        SettleError::RedoPending { id } => AgentsError::refused(
            "redo_pending",
            format!(
                "{} already has change request `{id}`; pass --replace to \
                 overwrite it",
                located.relative
            ),
        ),
    }
}
