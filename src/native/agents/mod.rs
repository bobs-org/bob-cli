//! Agent-run notes and the `bob agents` noun.
//!
//! An agent note (`<agents.folder>/<YYYY>/<stem>.md`, default folder
//! `agents`) names one SASE agent run that Bryan bound to a Bob task. Bob
//! writes every byte except the user-owned `## Notes` section: the v1
//! frontmatter facts plus one managed region between versioned markers that
//! holds the return callout, the evidence list, what other agents of the run
//! contributed, and a stamped timeline.
//! Agent-authored strings are rendered inert at the write boundary.
//!
//! The species is classified by folder (like mail notes), not by a
//! configured type, and is deliberately not a property-card species in v1.
//! The task line is written once when an agent is bound; every later state
//! change lands in the agent note. See
//! `docs/agents.md`.

pub(crate) mod accept;
pub(crate) mod accept_cli;
pub(crate) mod actor;
pub(crate) mod anchor;
pub(crate) mod anchor_cli;
pub(crate) mod bind;
pub(crate) mod bind_cli;
pub(crate) mod capacity;
pub(crate) mod cli;
pub(crate) mod contributions;
mod contributions_json;
pub(crate) mod drop_cli;
pub(crate) mod links;
pub(crate) mod log_run;
pub(crate) mod model;
pub(crate) mod note;
pub(crate) mod ownership;
pub(crate) mod place;
pub(crate) mod place_cli;
mod queued;
pub(crate) mod redo_cli;
pub(crate) mod refuse;
pub(crate) mod refuse_cli;
pub(crate) mod requests;
pub(crate) mod requests_cli;
pub(crate) mod residence;
pub(crate) mod store;
pub(crate) mod today;
pub(crate) mod today_cli;
pub(crate) mod today_receipt;
pub(crate) mod waits;

#[cfg(test)]
mod accept_tests;
#[cfg(test)]
mod anchor_tests;
#[cfg(test)]
mod bind_tests;
#[cfg(test)]
mod claim_tests;
#[cfg(test)]
mod contributions_tests;
#[cfg(test)]
mod dispatch_tests;
#[cfg(test)]
mod drop_tests;
#[cfg(test)]
mod instructions_tests;
#[cfg(test)]
mod linked_tests;
#[cfg(test)]
mod log_run_tests;
#[cfg(test)]
mod logged_tests;
#[cfg(test)]
mod recipe_tests;
#[cfg(test)]
mod redo_tests;
#[cfg(test)]
mod refuse_tests;
#[cfg(test)]
mod requests_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod today_tests;
