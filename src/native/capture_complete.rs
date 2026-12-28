mod auto_apply;
/// Cursor-aware completion for in-progress capture drafts.
/// Small facade; real logic lives in the child modules.
mod cancel;
mod candidates;
mod cli;
mod close_after;
mod complete;
mod dependents_estimate;
mod directives;
mod draft_candidates;
mod drawers;
mod engine;
mod machines;
mod merge;
mod model;
mod pomodoros;
mod question_answer;
mod records;
mod relationship_owner;
mod render;
mod shell;
mod snooze;
mod successor;
mod support;
mod task_tags;
mod task_types;
#[cfg(test)]
mod tests;
mod theme_menu;
mod transfer_assist;

pub(super) const COMMAND_NAME: &str = "bob capture-complete";

pub(crate) use cli::{build_cli, run};
pub(crate) use shell::shell_completion_for;
